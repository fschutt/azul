//! Which wrapped keys are taken without an entry, and from whom.

use std::collections::BTreeSet;

use azlin_keys::Epoch;
use azlin_regbase::SpaceId;
use azlin_teamlog::{NextGroupKey, Op, Role, Which, Wipe};
use azlin_wire::verbs::{KeyOf, MissingWrap, WhyUnsound, WrapAdded, WrapKind, WrappedKey};

use super::super::bed::*;
use super::super::AddsAs;
use crate::digest::registry_digest;
use crate::dispatch::spaces::give::NotGiven;
use crate::store::RegistryRead;
use crate::team_rows::{TeamFact, TeamKeyOf, TeamRowKey};

fn unsound(why: WhyUnsound) -> WrapAdded {
    WrapAdded::Unsound { why }
}

/// Bob let Alice's phone in while her laptop was off, so nobody had her key at hand. The laptop brings it as soon as it is on. When somebody
/// has her laptop one day, he cannot put rubbish in the place of the wrap that lies there.
#[test]
fn a_device_gets_the_key_from_another_one_and_nobody_replaces_it() {
    let mut bed = Bed::open();
    let phone = bed.change(vec![bed.phone_order()], Vec::new(), 10);
    bed.must(AddsAs::Member, phone, 10);
    let brought = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &brought, 20),
        WrapAdded::Stored
    );
    let another = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    assert_ne!(brought.envelope, another.envelope);
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &another, 30),
        WrapAdded::AlreadyThere
    );
    let key = TeamRowKey::Key {
        of: TeamKeyOf::Member(member(ALICE)),
        place: brought.place(),
    };
    let row = bed.fx.reg.team_row(&bed.account, &key);
    match row.expect("the store answers").map(|row| row.fact) {
        Some(TeamFact::Key(there)) => assert_eq!(there.envelope, brought.envelope),
        other => panic!("no key lies there: {other:?}"),
    }
}

/// A wrap gives nobody a right. The one who gets it has to have a claim to the key, the one who brings it too, and it says on its outside
/// what it is.
#[test]
fn a_wrap_for_somebody_without_a_claim_is_not_taken() {
    let mut bed = Bed::with_bob();
    let phone = bed.change(vec![bed.phone_order()], Vec::new(), 20);
    bed.must(AddsAs::Member, phone, 20);
    let by_laptop = |kind, epoch, to| bed.wrap(ALICES_LAPTOP, ALICE, kind, epoch, to);
    let for_the_phone = by_laptop(WrapKind::MemberKey, 1, ALICES_PHONE);
    // The link from the first key to a later one, on the way of a key for the phone.
    let mut moved = by_laptop(WrapKind::Older, 1, ALICES_PHONE);
    moved.kind = WrapKind::MemberKey;
    // It lies there for the phone, and only Mallory can open it.
    let mut for_mallory = by_laptop(WrapKind::MemberKey, 1, MALLORY);
    for_mallory.recipient = bed.id_of(ALICES_PHONE);
    let space = KeyOf::Space {
        space: SpaceId::from_bytes([1; 16]),
    };
    let cases: Vec<(u8, WrappedKey, WrapAdded)> = vec![
        (
            ALICES_LAPTOP,
            by_laptop(WrapKind::MemberKey, 1, MALLORY),
            WrapAdded::NoClaim,
        ),
        // Bob has no business with her key, and Mallory is not in the team
        (
            BOBS_LAPTOP,
            bed.wrap(BOBS_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE),
            WrapAdded::NoClaim,
        ),
        (
            MALLORY,
            bed.wrap(MALLORY, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE),
            WrapAdded::NoClaim,
        ),
        // she has made no second key
        (
            ALICES_LAPTOP,
            by_laptop(WrapKind::MemberKey, 2, ALICES_PHONE),
            WrapAdded::NotNewest,
        ),
        // nobody may open her files on the day on which she leaves
        (
            ALICES_LAPTOP,
            by_laptop(WrapKind::Escrow, 1, COMPANY),
            WrapAdded::NoClaim,
        ),
        (
            ALICES_LAPTOP,
            bed.no_envelope(space, WrapKind::SpaceKey, ALICES_PHONE),
            WrapAdded::NoClaim,
        ),
        // Alice's phone has sealed it, and her laptop says that it was itself
        (
            ALICES_LAPTOP,
            bed.wrap(ALICES_PHONE, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE),
            unsound(WhyUnsound::Signer),
        ),
        (ALICES_LAPTOP, moved, unsound(WhyUnsound::Context)),
        (ALICES_LAPTOP, for_mallory, unsound(WhyUnsound::Recipient)),
        (
            ALICES_LAPTOP,
            bed.no_envelope(for_the_phone.of, WrapKind::MemberKey, ALICES_PHONE),
            unsound(WhyUnsound::Suite),
        ),
    ];
    let before = registry_digest(&bed.fx.reg).expect("the store answers");
    for (by, wrap, says) in cases {
        assert_eq!(bed.brings_later(by, &wrap, 30), says, "{by}: {wrap:?}");
    }
    let after = registry_digest(&bed.fx.reg).expect("the store answers");
    assert_eq!(after, before);
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &for_the_phone, 30),
        WrapAdded::Stored
    );
}

/// Bob has joined, and sees numbers in the place of his colleagues until somebody seals him the key of the names. Mallory has stolen a laptop of
/// the company and is faster: she draws a key of her own, writes other names with it, and seals it to Bob. RED when the server takes any key
/// that says "the names of this account": it would lie in the place of the right one for good.
#[test]
fn the_key_of_the_names_is_the_one_of_the_first_entry() {
    let mut bed = Bed::with_bob();
    let wrong = bed.wrap_of_names(BOBS_LAPTOP, &bed.wrong_names_key(), BOB);
    assert_eq!(
        bed.brings_later(BOBS_LAPTOP, &wrong, 20),
        unsound(WhyUnsound::Context)
    );
    let mut second = bed.wrap_of_names(ALICES_LAPTOP, &bed.names_key(), BOB);
    second.epoch = Epoch::new(2).expect("a number from 1 on");
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &second, 20),
        WrapAdded::NotNewest
    );
    let right = bed.wrap_of_names(ALICES_LAPTOP, &bed.names_key(), BOB);
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &right, 21),
        WrapAdded::Stored
    );
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &right, 22),
        WrapAdded::AlreadyThere
    );
}

/// A guest sees one folder. With the key of the names he would know who else is in the company, and somebody who is in no team at all would too.
#[test]
fn a_guest_gets_no_names_and_brings_none() {
    let mut bed = Bed::open();
    let_in_a_guest(&mut bed);
    let names = bed.names_key();
    for (by, to) in [
        (ALICES_LAPTOP, BOB),
        (ALICES_LAPTOP, MALLORY),
        (BOBS_LAPTOP, ALICE),
        (MALLORY, ALICE),
    ] {
        let wrap = bed.wrap_of_names(by, &names, to);
        let says = bed.brings_later(by, &wrap, 20);
        assert_eq!(says, WrapAdded::NoClaim, "from {by} for {to}");
    }
}

/// Bob comes in as a guest of the account.
fn let_in_a_guest(bed: &mut Bed) {
    let guest = match invitation() {
        Op::MemberInvite {
            member,
            kind,
            invite_hash,
            groups,
            app,
            role: _,
        } => Op::MemberInvite {
            member,
            kind,
            role: Role::Guest,
            invite_hash,
            groups,
            app,
        },
        other => panic!("another order: {other:?}"),
    };
    let invites = bed.change(vec![says(ALICES_LAPTOP, guest)], Vec::new(), 10);
    bed.must(AddsAs::Member, invites, 10);
    let join = bed.join(11);
    bed.must(bed.invited(), join, 11);
}

/// Bob has joined, and nobody who has the key of the names was at a computer. Alice's laptop asks who still needs it, and brings it. Then nobody
/// does. Whoever is in no team, or is only a guest, does not hear who works here.
#[test]
fn whoever_works_here_hears_who_cannot_read_the_names() {
    let mut bed = Bed::with_bob();
    let bobs = MissingWrap {
        kind: WrapKind::Names,
        recipient: bed.id_of(BOB),
    };
    let asks = |bed: &Bed, by, from| bed.hears_who_misses(by, from, KeyOf::Names, 20);
    assert_eq!(asks(&bed, ALICE, ALICES_LAPTOP), Ok(vec![bobs]));
    assert_eq!(asks(&bed, MALLORY, MALLORY), Err(NotGiven::NoRight));
    let wrap = bed.wrap_of_names(ALICES_LAPTOP, &bed.names_key(), BOB);
    assert_eq!(wrap.recipient, bobs.recipient);
    assert_eq!(
        bed.brings_later(ALICES_LAPTOP, &wrap, 20),
        WrapAdded::Stored
    );
    assert_eq!(asks(&bed, ALICE, ALICES_LAPTOP), Ok(Vec::new()));

    let mut bed = Bed::open();
    let_in_a_guest(&mut bed);
    assert_eq!(asks(&bed, ALICE, ALICES_LAPTOP), Ok(Vec::new()));
    assert_eq!(asks(&bed, BOB, BOBS_LAPTOP), Err(NotGiven::NoRight));
}

/// Alice's phone makes her second key, and the link to the first one does not come with it. The phone brings it later, sealed to the second
/// key and to nothing else: whoever has a device alone is not to get the old key by this way.
#[test]
fn an_older_key_is_sealed_to_the_newest_one() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let wraps = vec![
        bed.wrap(ALICES_PHONE, ALICE, WrapKind::MemberKey, 2, ALICES_PHONE),
        bed.wrap(ALICES_PHONE, ALICE, WrapKind::Recovery, 2, ALICES_PAPER),
    ];
    let change = bed.change(bed.one_goes(ALICES_LAPTOP, ALICES_PHONE), wraps, 20);
    bed.must(AddsAs::Member, change, 20);

    let older = |epoch, to| bed.wrap(ALICES_PHONE, ALICE, WrapKind::Older, epoch, to);
    let cases = [
        (older(1, ALICES_PHONE), WrapAdded::NoClaim),
        (older(2, ALICES_NEXT_KEY), WrapAdded::NotNewest),
        (older(1, ALICES_NEXT_KEY), WrapAdded::Stored),
    ];
    for (wrap, says) in cases {
        assert_eq!(bed.brings_later(ALICES_PHONE, &wrap, 30), says, "{wrap:?}");
    }
}

/// The company makes a recovery key, and Bob agrees that it may open his files on the day on which he leaves. Both entries come from an
/// admin, who does not have Bob's key. So Bob's laptop brings the wrap, and only from the day on which he has agreed. Until it is there, Alice
/// hears that it is missing: on the day on which Bob leaves it would be too late.
#[test]
fn the_key_for_the_company_comes_from_the_person_himself() {
    let mut bed = Bed::with_bob();
    let escrow = Op::EscrowSet {
        escrow_pub: bed.seal_public(COMPANY),
        holders: BTreeSet::from([member(ALICE)]),
    };
    let change = bed.change(vec![says(ALICES_LAPTOP, escrow)], Vec::new(), 20);
    bed.must(AddsAs::Member, change, 20);
    let now = 21 + A_DAY;
    let wrap = bed.wrap(BOBS_LAPTOP, BOB, WrapKind::Escrow, 1, COMPANY);
    assert_eq!(
        bed.brings_later(BOBS_LAPTOP, &wrap, now),
        WrapAdded::NoClaim
    );
    let managed = Op::MemberManaged {
        member: member(BOB),
        managed: true,
    };
    let agrees = Says {
        along: vec![BOBS_LAPTOP],
        ..says(ALICES_LAPTOP, managed)
    };
    let of = |who| KeyOf::Member {
        member: member(who),
    };
    let alice = |bed: &Bed| bed.hears_who_misses(ALICE, ALICES_LAPTOP, of(BOB), now);
    assert_eq!(alice(&bed), Ok(Vec::new()), "Bob has not agreed");
    let change = bed.change(vec![agrees], Vec::new(), now);
    bed.must(AddsAs::Member, change, now);
    let for_the_company = MissingWrap {
        kind: WrapKind::Escrow,
        recipient: wrap.recipient,
    };
    assert_eq!(alice(&bed), Ok(vec![for_the_company]));
    // Bob is no admin, so he hears nothing about Alice.
    let bob = bed.hears_who_misses(BOB, BOBS_LAPTOP, of(ALICE), now);
    assert_eq!(bob, Err(NotGiven::NoRight));
    assert_eq!(bed.brings_later(BOBS_LAPTOP, &wrap, now), WrapAdded::Stored);
    assert_eq!(alice(&bed), Ok(Vec::new()));
}

/// Alice makes the key of "sales" and nobody else has it yet. Whoever is in the group brings it to the others. Alice's phone goes out and she
/// has no new key: then nobody seals anything to the old one, because the phone could open it.
#[test]
fn the_key_of_a_group_comes_from_whoever_is_in_it() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let key = Op::GroupRekey {
        group: group(1),
        keys: NextGroupKey {
            epoch: Epoch::FIRST,
            public: bed.seal_public(SALES),
        },
    };
    let orders = [new_group(1), into_group(1, ALICE), into_group(1, BOB), key];
    let orders = orders.map(|op| says(ALICES_LAPTOP, op)).to_vec();
    let change = bed.change(orders, Vec::new(), 30);
    bed.must(AddsAs::Member, change, 30);

    let sales = |by, to| bed.wrap_of_group(by, group(1), SALES, to);
    let (for_bob, for_alice) = (sales(ALICES_LAPTOP, BOB), sales(BOBS_LAPTOP, ALICE));
    let mut key_2 = sales(ALICES_LAPTOP, BOB);
    key_2.epoch = Epoch::new(2).expect("a number from 1 on");
    let cases = [
        (
            ALICES_LAPTOP,
            sales(ALICES_LAPTOP, MALLORY),
            WrapAdded::NoClaim,
        ),
        (MALLORY, sales(MALLORY, BOB), WrapAdded::NoClaim),
        (ALICES_LAPTOP, key_2, WrapAdded::NotNewest),
        (ALICES_LAPTOP, for_bob, WrapAdded::Stored),
    ];
    for (by, wrap, says) in cases {
        assert_eq!(bed.brings_later(by, &wrap, 40), says, "{by}: {wrap:?}");
    }

    let goes = Op::DeviceRemove {
        which: Which::One {
            device: device(ALICES_PHONE),
        },
        wipe: Wipe::Keep,
    };
    let change = bed.change(vec![says(ALICES_PHONE, goes)], Vec::new(), 50);
    bed.must(AddsAs::Member, change, 50);
    assert_eq!(
        bed.brings_later(BOBS_LAPTOP, &for_alice, 60),
        WrapAdded::KeyDue
    );
}
