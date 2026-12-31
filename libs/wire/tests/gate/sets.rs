//! Lists in which nothing may stand twice: the changes of a link, the wrapped keys of a change, and what a device watches.

use azlin_regbase::{
    AccountId, LeaderTime, LogIndex, MemberId, MetaGroupEpoch, MetaGroupId, SpaceId,
};
use azlin_seams::{Epoch, KeyId};
use azlin_wire::{
    bad::Bad,
    body::Body,
    head::Header,
    ids::Fingerprint,
    values::{Envelope, Setting, Switch},
    verbs::*,
};

use crate::samples::{
    chain::{space_change, team_entry},
    list, place, region, signatures, space, NOW,
};

fn space_of(byte: u8) -> SpaceId {
    SpaceId::from_bytes([byte; 16])
}

// ---- the changes of a link ----

fn person(member: u8, key: u8) -> LinkChange {
    LinkChange::Person {
        wrap: LinkWrap {
            member: MemberId::from_bytes([member; 16]),
            key: KeyId::from_bytes([key; 32]),
            envelope: Envelope::new(vec![key]).unwrap(),
        },
    }
}

/// Two values for one option would be two links: on one server the last one counts, on another the first.
#[test]
fn an_option_of_a_link_is_changed_once() {
    let check = |changes: &[LinkChange]| {
        let body = LinkChanges {
            changes: list(changes.to_vec()),
        };
        let bytes = body.encode().unwrap();
        assert_eq!(LinkChanges::read(&bytes).is_ok(), body.check().is_ok());
        body.check()
    };
    let friday = LinkChange::Expires {
        to: Setting::Is(LeaderTime::from_secs(NOW)),
    };
    let never = LinkChange::Expires { to: Setting::Unset };
    let upload = LinkChange::Upload { to: Switch::On };
    assert_eq!(check(&[friday.clone(), upload.clone()]), Ok(()));

    let wrong = Err(Bad::NotAllowed { field: "changes" });
    assert_eq!(check(&[friday.clone(), never]), wrong, "two ends");
    assert_eq!(check(&[upload.clone(), friday]), wrong, "not in order");

    // Several people come in with one change, each of them once.
    assert_eq!(check(&[upload, person(1, 9), person(2, 8)]), Ok(()));
    assert_eq!(check(&[person(1, 8), person(1, 9)]), wrong, "Anna twice");
    assert_eq!(check(&[person(2, 8), person(1, 9)]), wrong);
}

// ---- wrapped keys ----

fn wrap(kind: WrapKind, of: KeyOf, epoch: u32, recipient: u8) -> WrappedKey {
    WrappedKey {
        kind,
        epoch: Epoch::new(epoch).unwrap(),
        recipient: KeyId::from_bytes([recipient; 32]),
        of,
        envelope: Envelope::new(vec![recipient]).unwrap(),
    }
}

/// The three bodies that bring wraps have one rule.
fn brought(keys: &[WrappedKey]) -> Result<(), Bad> {
    let team = TeamChange {
        entries: list(vec![team_entry()]),
        keys: list(keys.to_vec()),
        note: Setting::Unset,
    };
    let space = SpaceChange {
        keys: list(keys.to_vec()),
        ..space_change()
    };
    let later = NewWraps {
        keys: list(keys.to_vec()),
        damaged: list(vec![]),
    };
    let answers = [team.check(), space.check(), later.check()];
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0], answers[2]);
    answers[0]
}

/// The list goes to the node with a new key and comes back to a device, and both times the same rule holds.
#[test]
fn each_account_of_guests_has_one_place() {
    let places = |accounts: &[u8]| GuestPlaces {
        places: list(
            accounts
                .iter()
                .map(|account| GuestPlace {
                    account: AccountId::from_bytes([*account; 16]),
                    place: place(4),
                })
                .collect(),
        ),
    };
    let wrong = Err(Bad::NotAllowed { field: "places" });
    for (accounts, said) in [
        (&[1, 2][..], Ok(())),
        (&[2, 2][..], wrong),
        (&[2, 1][..], wrong),
    ] {
        let guests = places(accounts);
        assert_eq!(guests.check(), said, "{accounts:?}");
        let change = SpaceChange {
            guests: Setting::Is(guests),
            ..space_change()
        };
        assert_eq!(change.check(), said, "{accounts:?} with a new key");
    }
}

#[test]
fn a_wrap_is_brought_once() {
    let anna = KeyOf::Member {
        member: MemberId::from_bytes([1; 16]),
    };
    let sales = |id| KeyOf::Group {
        group: azlin_regbase::UserGroupId::from_bytes([id; 16]),
    };
    // Bob is in two groups, and both get key 7 in one change.
    let bob = [
        wrap(WrapKind::GroupKey, sales(1), 7, 0xb0),
        wrap(WrapKind::GroupKey, sales(2), 7, 0xb0),
    ];
    assert_eq!(brought(&bob), Ok(()));
    let twice = [bob[0].clone(), bob[1].clone(), bob[0].clone()];
    assert_eq!(brought(&twice), Err(Bad::NotAllowed { field: "keys" }));
    // Key 7 of Anna for her two devices, and key 6 for whoever has key 7.
    let new_key = [
        wrap(WrapKind::MemberKey, anna, 7, 0xa1),
        wrap(WrapKind::MemberKey, anna, 7, 0xa0),
        wrap(WrapKind::Older, anna, 6, 0xa7),
    ];
    assert_eq!(brought(&new_key), Ok(()));
}

/// Rubbish was sealed to Bob, and he calls it damaged. The good one comes from another device. A device that brings both at once is refused: with one
/// stolen device somebody could otherwise replace the only good wrap.
#[test]
fn nobody_calls_a_wrap_damaged_and_replaces_it_himself() {
    let sales = KeyOf::Group {
        group: azlin_regbase::UserGroupId::from_bytes([1; 16]),
    };
    let to = |recipient| wrap(WrapKind::GroupKey, sales, 7, recipient);
    let asked = |keys: &[WrappedKey], damaged: &[WrappedKey]| {
        NewWraps {
            keys: list(keys.to_vec()),
            damaged: list(damaged.iter().map(WrappedKey::at).collect()),
        }
        .check()
    };
    let wrong = Err(Bad::NotAllowed { field: "keys" });
    assert_eq!(asked(&[to(0xb0)], &[to(0xb1)]), Ok(()));
    assert_eq!(asked(&[], &[to(0xb1)]), Ok(()));
    assert_eq!(asked(&[to(0xb1)], &[to(0xb1)]), wrong);
    assert_eq!(asked(&[], &[to(0xb1), to(0xb1)]), wrong);
    assert_eq!(asked(&[], &[]), wrong);
    let of_a_person = wrap(WrapKind::MemberKey, sales, 7, 0xb1);
    let not_fitting = Err(Bad::NotAllowed { field: "of" });
    assert_eq!(asked(&[], &[of_a_person]), not_fitting);
}

/// Nobody signs whose key it is. So a wrap whose kind says something else is refused before anybody looks for its entry.
#[test]
fn the_kind_of_a_wrap_fits_to_whose_key_it_is() {
    let member = KeyOf::Member {
        member: MemberId::from_bytes([1; 16]),
    };
    let group = KeyOf::Group {
        group: azlin_regbase::UserGroupId::from_bytes([1; 16]),
    };
    let space = KeyOf::Space { space: space() };
    let fitting = |kind: WrapKind| match kind {
        WrapKind::MemberKey | WrapKind::Escrow | WrapKind::Recovery => vec![member],
        WrapKind::GroupKey => vec![group],
        WrapKind::SpaceKey => vec![space],
        WrapKind::Older => vec![member, space],
        WrapKind::Names => vec![KeyOf::Names],
    };
    for kind in WrapKind::ALL {
        for of in [member, group, space, KeyOf::Names] {
            let expected = if fitting(*kind).contains(&of) {
                Ok(())
            } else {
                Err(Bad::NotAllowed { field: "of" })
            };
            let answer = brought(&[wrap(*kind, of, 7, 0xa0)]);
            assert_eq!(answer, expected, "{kind:?} of {of:?}");
        }
    }
}

// ---- what a device watches ----

#[test]
fn a_space_is_wanted_with_one_level() {
    let check = |spaces: &[u8]| {
        let wanted = |space: &u8| WantedSpace {
            space: space_of(*space),
            level: Level::Live,
        };
        let wanted = list(spaces.iter().map(wanted).collect());
        WatchWish {
            wish: Wish::Spaces { wanted },
        }
        .check()
    };
    assert_eq!(check(&[1, 2]), Ok(()));
    let wrong = Err(Bad::NotAllowed { field: "wanted" });
    assert_eq!(check(&[1, 1]), wrong);
    assert_eq!(check(&[2, 1]), wrong);
}

/// A part from the last space to the first has no space in it. Its hash is the same on both sides, and a change in it would never be found.
#[test]
fn the_parts_of_the_list_of_spaces_follow_each_other() {
    let wish = |parts: &[(u8, u8)]| {
        let range = |(from, to): &(u8, u8)| SpaceRange {
            from: space_of(*from),
            to: space_of(*to),
            fingerprint: Fingerprint::from_bytes([0x1d; 32]),
        };
        let ranges = list(parts.iter().map(range).collect());
        WatchWish {
            wish: Wish::Compare { ranges },
        }
        .check()
    };
    let news = |parts: &[(u8, u8)]| {
        let span = |(from, to): &(u8, u8)| SpaceSpan {
            from: space_of(*from),
            to: space_of(*to),
        };
        let spans = list(parts.iter().map(span).collect());
        WatchNews {
            at: Position {
                group: MetaGroupId::new(2),
                epoch: MetaGroupEpoch::new(1),
                index: LogIndex::new(7),
            },
            news: News::Differ { spans },
        }
        .check()
    };
    for good in [&[(1, 1)][..], &[(1, 4), (5, 9)], &[(1, 4), (6, 6)]] {
        assert_eq!((wish(good), news(good)), (Ok(()), Ok(())), "{good:?}");
    }
    for bad in [&[(4, 1)][..], &[(1, 4), (4, 9)], &[(5, 9), (1, 4)]] {
        assert_eq!(wish(bad), Err(Bad::NotAllowed { field: "ranges" }));
        assert_eq!(news(bad), Err(Bad::NotAllowed { field: "spans" }));
    }
}

// ---- a new home for a space ----

/// The order is signed for one space and one other region. The node looked up the right of the sender for the space of the question.
#[test]
fn an_order_for_another_space_or_for_no_move_is_refused() {
    let promote = |order| SignedPromote {
        order,
        signatures: signatures(),
        passkeys: list(vec![crate::samples::passkey()]),
    };
    let good = promote(region::order());
    assert_eq!(good.check(), Ok(()));
    let asked = |space| SpacePromote { space };
    assert_eq!(good.answers(&asked(space())), Ok(()));
    assert_eq!(
        good.answers(&asked(space_of(9))),
        Err(Bad::NotAllowed { field: "space" })
    );
    let nowhere = PromoteOrder {
        to: region::order().home,
        ..region::order()
    };
    assert_eq!(
        promote(nowhere).check(),
        Err(Bad::NotAllowed { field: "to" })
    );
}
