//! Who gets which sealed keys when he asks.

use azlin_space_log::UpTo;
use azlin_spaces::{FileRequest, GrantRole, HistoryMode, SpaceOp};
use azlin_teamlog::Op;
use azlin_wire::values::SealedNote;

use super::super::bed::*;
use super::super::lists::NoMemory;
use super::*;
use crate::damaged::Called;
use crate::store::Change;
use crate::team_rows::TeamRowOf;
use crate::testkit::FaultyRead;

/// A group below "sales".
const BERLIN: u8 = 10;

const NOBODY_THERE: u8 = 77;

fn who(n: u8) -> Who {
    Who {
        account: account(),
        member: member(n),
        device: Some(device(n)),
    }
}

fn first(of: KeysOf) -> SpaceKeyGet {
    SpaceKeyGet {
        of,
        from: Epoch::FIRST,
        after: Setting::Unset,
    }
}

fn asks(bed: &Bed, by: &Who, ask: &SpaceKeyGet) -> Given {
    let checks = checks(bed.teams, &NoMemory);
    let given = given(&bed.reg, &checks, by, &account(), ask, at(bed.now));
    given.expect("a registry that answers")
}

/// What `n` gets when he asks for the first time.
fn gets(bed: &Bed, n: u8, of: KeysOf) -> Given {
    asks(bed, &who(n), &first(of))
}

/// The places of the keys that he gets, all in one part.
fn places(bed: &Bed, n: u8, of: KeysOf) -> Vec<WrapPlace> {
    match gets(bed, n, of) {
        Given::Keys(Part { keys, rest }) => {
            assert_eq!(rest, Rest::End);
            keys.iter().map(WrappedKey::place).collect()
        }
        other => panic!("no keys: {other:?}"),
    }
}

/// A sealed key lies there. What is inside is looked at when it comes, and not when somebody asks for it.
fn lies_there(bed: &mut Bed, of: TeamKeyOf, kind: WrapKind, number: u32, recipient: KeyId) {
    let key = TeamKey {
        of,
        place: WrapPlace {
            epoch: epoch(number),
            kind,
            recipient,
        },
        envelope: wrapped(WrapKind::SpaceKey, recipient, number).envelope,
        called: Called::Never,
    };
    let row = TeamRowOf {
        account: account(),
        fact: TeamFact::Key(key),
    };
    bed.commits(&[Change::PutTeamRow(row)]);
}

fn key_of_the_laptop(n: u8) -> KeyId {
    id_of(&keys(n))
}

/// Bob's laptop asks for his own keys. It gets the ones that it can open and the ones with which he comes back when he has lost everything. What is
/// sealed to his other laptop or for the company stays away, and so does all of this for anybody else.
#[test]
fn a_device_gets_what_is_sealed_to_it_and_no_more() {
    let mut bed = Bed::before();
    let his = TeamKeyOf::Member(member(BOB));
    let (laptop, other) = (key_of_the_laptop(BOB), key_of_the_laptop(0x99));
    let (company, way) = (key_of_the_laptop(0x98), key_of_the_laptop(0x97));
    for (kind, number, recipient) in [
        (WrapKind::MemberKey, 1, laptop),
        (WrapKind::MemberKey, 1, other),
        (WrapKind::Older, 1, laptop),
        (WrapKind::MemberKey, 2, laptop),
        (WrapKind::Escrow, 2, company),
        (WrapKind::Recovery, 2, way),
    ] {
        lies_there(&mut bed, his, kind, number, recipient);
    }
    let his_places = places(&bed, BOB, KeysOf::Owner).into_iter();
    let his_places: Vec<_> = his_places
        .map(|place| (place.epoch.get(), place.kind, place.recipient))
        .collect();
    let expected = [
        (1, WrapKind::MemberKey, laptop),
        (1, WrapKind::Older, laptop),
        (2, WrapKind::MemberKey, laptop),
        (2, WrapKind::Recovery, way),
    ];
    assert_eq!(his_places, expected);
    assert!(places(&bed, CAROL, KeysOf::Owner).is_empty());
    bed.leaves(BOB);
    let gone = gets(&bed, BOB, KeysOf::Owner);
    assert_eq!(gone, Given::Not(NotGiven::NoRight));
}

/// A thief let a laptop in with Bob's paper, and it waits. On a server whose clock runs ahead the wait seems to be over, but the row still says that it
/// waits: the laptop gets no key, and nobody is asked to seal one to it. The same holds for a phone that was thrown out before the log was set back
/// to an older copy.
#[test]
fn a_device_gets_no_key_before_its_row_says_so() {
    const NEW: u8 = 0x96;
    let mut bed = Bed::before();
    let his = TeamKeyOf::Member(member(BOB));
    let (laptop, new, way) = (
        key_of_the_laptop(BOB),
        id_of(&keys(NEW)),
        key_of_the_laptop(0x97),
    );
    let add = Op::DeviceAdd {
        member: member(BOB),
        device: device(NEW),
        keys: keys(NEW),
        note: None,
    };
    bed.team_adds(ALICE, &[], add);
    let waits = bed
        .team()
        .device(&device(NEW))
        .and_then(|device| device.hold);
    bed.now = waits.expect("it has to wait").as_secs() + 1;
    lies_there(&mut bed, his, WrapKind::MemberKey, 1, new);
    lies_there(&mut bed, his, WrapKind::Recovery, 1, way);
    let asks_with_it = Who {
        device: Some(device(NEW)),
        ..who(BOB)
    };
    let own = first(KeysOf::Owner);
    let without = first(KeysOf::Missing {
        of: KeyOf::Member {
            member: member(BOB),
        },
    });
    let named = |bed: &Bed| match asks(bed, &who(BOB), &without) {
        Given::Missing { wraps, .. } => wraps.iter().map(|wrap| wrap.recipient).collect::<Vec<_>>(),
        other => panic!("no list: {other:?}"),
    };

    let nothing = Given::Keys(Part {
        keys: Vec::new(),
        rest: Rest::End,
    });
    assert_eq!(asks(&bed, &asks_with_it, &own), nothing, "no row at all");
    for state in [DeviceState::Pending, DeviceState::Revoked] {
        bed.has_the_row(NEW, BOB, state);
        assert_eq!(asks(&bed, &asks_with_it, &own), nothing, "{state:?}");
    }
    assert_eq!(
        named(&bed),
        [laptop],
        "only the laptop that counts misses one"
    );

    bed.has_the_row(NEW, BOB, DeviceState::Active);
    let Given::Keys(part) = asks(&bed, &asks_with_it, &own) else {
        panic!("it counts now");
    };
    let recipients: Vec<KeyId> = part.keys.iter().map(|key| key.recipient).collect();
    assert_eq!(recipients, [new, way]);
    // It has a wrap already, so only the other laptop misses one. Without its row that one is not named either.
    assert_eq!(named(&bed), [laptop]);
    bed.has_the_row(BOB, BOB, DeviceState::Revoked);
    assert!(named(&bed).is_empty());
}

/// Bob was taken out, and then an older copy of the log came back. The log has him again, and his row says that he is out. He gets no key of any kind,
/// also not the ones that are sealed to his own key, which his laptop still has.
#[test]
fn whoever_is_out_by_his_row_gets_no_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let id = bed.key_of(&person(BOB)).expect("a key of his own");
    let sales = TeamKeyOf::Group(group(SALES));
    lies_there(&mut bed, sales, WrapKind::GroupKey, 1, id);
    let group = group(SALES);
    let space = SPACE;
    let kinds = [
        KeysOf::Owner,
        KeysOf::Group { group },
        KeysOf::Space { space },
        KeysOf::Missing {
            of: KeyOf::Group { group },
        },
        KeysOf::Missing {
            of: KeyOf::Space { space },
        },
    ];
    let no = Given::Not(NotGiven::NoRight);
    for of in kinds {
        assert_ne!(gets(&bed, BOB, of), no, "{of:?} while he is in");
    }
    for state in [MemberState::Suspended, MemberState::Removed] {
        bed.person_has_the_row(BOB, state);
        for of in kinds.into_iter().chain([KeysOf::Note]) {
            assert_eq!(gets(&bed, BOB, of), no, "{of:?} {state:?}");
        }
    }
}

/// The key of a group is sealed to each of its people. Each one gets his own wrap, and whoever is not in it does not even hear that there is one.
#[test]
fn each_one_in_a_group_gets_his_own_wrap() {
    let mut bed = Bed::before();
    let sales = TeamKeyOf::Group(group(SALES));
    let of = KeysOf::Group {
        group: group(SALES),
    };
    let mut ids = Vec::new();
    for n in [BOB, CAROL] {
        let id = bed.key_of(&person(n)).expect("a key of his own");
        lies_there(&mut bed, sales, WrapKind::GroupKey, 1, id);
        ids.push((n, id));
    }
    for (n, id) in ids {
        let his: Vec<KeyId> = places(&bed, n, of)
            .iter()
            .map(|place| place.recipient)
            .collect();
        assert_eq!(his, [id]);
    }
    let nobodys = KeysOf::Group {
        group: group(NOBODY_THERE),
    };
    for (n, of) in [(DAVE, of), (BOB, nobodys)] {
        assert_eq!(gets(&bed, n, of), Given::Not(NotGiven::NoRight));
    }
}

/// Dave is in "Berlin", which is a part of "sales". The key of "sales" is sealed to the key of "Berlin", and he can open it with that.
#[test]
fn a_group_below_gets_the_key_of_the_one_above() {
    let mut bed = Bed::before();
    let berlin = Op::GroupCreate {
        group: group(BERLIN),
        parent: Some(group(SALES)),
    };
    bed.team_adds(ALICE, &[], berlin);
    bed.puts(DAVE, BERLIN, true);
    bed.gives_a_group_its_key(BERLIN, 1);
    let id = bed.key_of(&team_of(BERLIN)).expect("the key of the group");
    let sales = TeamKeyOf::Group(group(SALES));
    lies_there(&mut bed, sales, WrapKind::GroupKey, 1, id);
    let of = KeysOf::Group {
        group: group(SALES),
    };
    let his: Vec<KeyId> = places(&bed, DAVE, of)
        .iter()
        .map(|place| place.recipient)
        .collect();
    assert_eq!(his, [id]);
}

/// Bob's old laptop has left a note for the new one. Nobody else gets it, and a laptop without a note hears that there is none.
#[test]
fn a_note_is_for_one_device() {
    let mut bed = Bed::before();
    let note = SealedNote::new(vec![1, 2, 3]).expect("a short note");
    let row = TeamRowOf {
        account: account(),
        fact: TeamFact::Note(device(BOB), note.clone()),
    };
    bed.commits(&[Change::PutTeamRow(row)]);
    assert_eq!(gets(&bed, BOB, KeysOf::Note), Given::Note(note));
    let none = Given::Not(NotGiven::NoSuch(Missing::Person));
    assert_eq!(gets(&bed, CAROL, KeysOf::Note), none);
}

/// Whoever reads in a space gets its keys. A space that is not there and one that is closed to him give two answers here. The server gives one: it asks
/// for his right before.
#[test]
fn the_keys_of_a_space_are_for_its_readers() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let of = KeysOf::Space { space: SPACE };
    assert_eq!(places(&bed, BOB, of).len(), 1);
    assert_eq!(gets(&bed, DAVE, of), Given::Not(NotGiven::NoRight));
    let other = KeysOf::Space { space: OTHER_SPACE };
    let none = Given::Not(NotGiven::NoSuch(Missing::Space));
    assert_eq!(gets(&bed, BOB, other), none);
}

/// "Who has no key yet?" is answered to somebody who has the key himself, about the newest one.
#[test]
fn only_a_reader_hears_who_has_no_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    bed.gets_a_key(UpTo::Nothing);
    bed.makes_a_manager(BOB);
    let of = KeysOf::Missing {
        of: KeyOf::Space { space: SPACE },
    };
    let ask = |number| SpaceKeyGet {
        from: epoch(number),
        ..first(of)
    };
    let bobs = bed.key_of(&person(BOB)).expect("a key of his own");
    let wraps = vec![MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: bobs,
    }];
    let rest = Rest::End;
    assert_eq!(
        asks(&bed, &who(CAROL), &ask(2)),
        Given::Missing { wraps, rest }
    );
    let newest = epoch(2);
    for number in [1, 3] {
        let other = Given::Not(NotGiven::OtherKey { newest });
        assert_eq!(asks(&bed, &who(CAROL), &ask(number)), other);
    }
    let no = Given::Not(NotGiven::NoRight);
    assert_eq!(asks(&bed, &who(DAVE), &ask(2)), no);
}

/// Dave sends files to a request, and his grant says to which. He may see who made it. A request that has ended, that never was, or that is somebody
/// else's gives him the same answer.
#[test]
fn whoever_sends_files_may_see_who_made_the_request() {
    let mut bed = Bed::new(HistoryMode::Full);
    let photos = RequestId::from_bytes([0x72; 16]);
    for (request, n) in [(INBOX, DAVE), (photos, 9)] {
        let request = FileRequest {
            request,
            key: seal_public(n),
            writer: None,
            expires: None,
            most_files: FileRequest::START_FILES,
            most_bytes: FileRequest::START_SIZE,
        };
        bed.does(ALICE, SpaceOp::RequestSet(request), Vec::new());
    }
    let his = bed.key_of(&person(DAVE)).expect("his key");
    let address = wrapped(WrapKind::RequestAddress, his, 1);
    let sends = GrantRole::Uploader { request: INBOX };
    bed.does(ALICE, grant(person(DAVE), sends), vec![address]);
    let of = |request| KeysOf::Request {
        space: SPACE,
        request,
    };
    let proof = |request| Given::RequestProof {
        space: SPACE,
        request,
    };
    let none = Given::Not(NotGiven::NoSuch(Missing::Request));
    assert_eq!(gets(&bed, DAVE, of(INBOX)), proof(INBOX));
    assert_eq!(gets(&bed, ALICE, of(photos)), proof(photos));
    let nobodys = RequestId::from_bytes([0x73; 16]);
    for (n, request) in [
        (DAVE, photos),
        (BOB, INBOX),
        (DAVE, nobodys),
        (ALICE, nobodys),
    ] {
        assert_eq!(gets(&bed, n, of(request)), none, "{n}");
    }
    bed.does(ALICE, SpaceOp::RequestEnd { request: INBOX }, Vec::new());
    assert_eq!(gets(&bed, DAVE, of(INBOX)), none);
}

/// Bob has had many keys, more than fit into one answer. The parts follow one another, each key comes once, and every part that says "more" has one.
#[test]
fn the_parts_of_many_keys_are_all_of_them() {
    let mut bed = Bed::before();
    let his = TeamKeyOf::Member(member(BOB));
    let laptop = key_of_the_laptop(BOB);
    let count = 2 * u32::try_from(KEYS_PART).expect("a small number") + 1;
    for number in 1..=count {
        lies_there(&mut bed, his, WrapKind::Older, number, laptop);
    }
    let mut came = Vec::new();
    let mut ask = first(KeysOf::Owner);
    loop {
        let Given::Keys(Part { keys, rest }) = asks(&bed, &who(BOB), &ask) else {
            panic!("he has keys");
        };
        let last = keys.last().expect("a part with a key").place();
        came.extend(keys.iter().map(|key| key.epoch.get()));
        match rest {
            Rest::More => ask.after = Setting::Is(last),
            Rest::End => break,
        }
    }
    assert_eq!(came, (1..=count).collect::<Vec<u32>>());
}

/// A row that cannot be read is never "there is no key": the person would hear that he has lost his files.
#[test]
fn a_row_that_cannot_be_read_is_not_a_missing_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let laptop = key_of_the_laptop(BOB);
    let his = TeamKeyOf::Member(member(BOB));
    lies_there(&mut bed, his, WrapKind::MemberKey, 1, laptop);
    let id = bed.key_of(&person(BOB)).expect("a key of his own");
    let sales = TeamKeyOf::Group(group(SALES));
    lies_there(&mut bed, sales, WrapKind::GroupKey, 1, id);
    let space = KeyOf::Space { space: SPACE };
    for of in [
        KeysOf::Owner,
        KeysOf::Note,
        KeysOf::Space { space: SPACE },
        KeysOf::Group {
            group: group(SALES),
        },
        KeysOf::Missing { of: space },
    ] {
        let whole = gets(&bed, BOB, of);
        let checks = checks(bed.teams, &NoMemory);
        let mut nth = 1;
        loop {
            let rows = FaultyRead::new(&bed.reg, nth);
            let said = given(
                &rows,
                &checks,
                &who(BOB),
                &account(),
                &first(of),
                at(bed.now),
            );
            if rows.calls() < nth {
                assert_eq!(said, Ok(whole));
                break;
            }
            assert_eq!(said, Err(StoreError::Unavailable), "{of:?}, read {nth}");
            nth += 1;
        }
    }
}
