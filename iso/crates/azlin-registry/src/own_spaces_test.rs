//! Which spaces somebody hears of, with the logs of two companies as their servers keep them.

use azlin_creds::{Scope, Scopes};
use azlin_guest_proof::testkit::{group, member, Company};
use azlin_regbase::{AccountRole, MemberKind};
use azlin_spaces::{GrantState, Grantee};
use azlin_teamlog::Op;
use azlin_wire::refuse::WhatRevoked;

use super::*;
use crate::check::{Known, Reach};
use crate::dispatch::guests::tests::{
    a_shared_folder, alices, as_guest, doras, Bed, ALICE, BOB, CARL, DIARY, DORA, ERIN, EUROPE,
    FRED, PHOTOS,
};
use crate::rows::{AppFacts, AppScopes, MemberState};
use crate::store::Change;
use crate::testkit::FaultyRead;

/// The numbers and accounts of the whole list. It fits into one part.
fn hears(bed: &Bed, known: &Known) -> Vec<(SpaceId, AccountId)> {
    match asks(bed, known, None) {
        OwnSpaces::Part {
            spaces,
            rest: SpacesRest::End,
        } => spaces.iter().map(|own| (own.space, own.account)).collect(),
        other => panic!("no whole list: {other:?}"),
    }
}

fn asks(bed: &Bed, known: &Known, after: Option<SpaceId>) -> OwnSpaces {
    let asker = Asker::Known(Box::new(known.clone()));
    own_spaces(&bed.fx.reg, &bed.teams, &asker, after, bed.now).expect("the store answers")
}

/// Dora is a guest in the photos of Alice's company, and has a folder in her own one.
#[test]
fn a_guest_finds_the_space_of_the_other_account() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    bed.has_rows(&theirs, FRED);
    let dora = bed.credential(&theirs, DORA);
    assert_eq!(hears(&bed, &dora), [(PHOTOS, ours.account())]);

    let sketches = SpaceId::from_bytes([0x50; 16]);
    let taxes = SpaceId::from_bytes([0x60; 16]);
    for space in [sketches, taxes] {
        bed.has_folder(&theirs, space);
        let to = Grantee::Member(member(DORA));
        bed.lets_in(&theirs, space, to, GrantState::Active);
    }
    let all = [
        (sketches, theirs.account()),
        (PHOTOS, ours.account()),
        (taxes, theirs.account()),
    ];
    assert_eq!(hears(&bed, &dora), all);

    // He is in the same company as Dora, and was let in nowhere.
    let fred = bed.credential(&theirs, FRED);
    assert_eq!(hears(&bed, &fred), []);
}

#[test]
fn a_right_of_a_group_and_one_of_the_group_above_it_count() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    // the grant is for "europe", and Carl is in "sales" below it
    bed.has_rows(&ours, CARL);
    let carl = bed.credential(&ours, CARL);
    assert_eq!(hears(&bed, &carl), [(PHOTOS, ours.account())]);
}

/// Dora is taken out of the folder, and Bob too. Erin still has the diary. None of the credentials was given out anew.
#[test]
fn who_was_taken_out_does_not_hear_of_it() {
    let (ours, mut theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    bed.has_rows(&ours, BOB);
    bed.has_rows(&ours, ERIN);
    let dora = bed.credential(&theirs, DORA);
    let bob = bed.credential(&ours, BOB);
    let erin = bed.credential(&ours, ERIN);
    assert_eq!(hears(&bed, &bob), [(PHOTOS, ours.account())]);

    let ended = GrantState::Revoked;
    bed.lets_in(&ours, PHOTOS, as_guest(&theirs, DORA), ended);
    bed.lets_in(&ours, PHOTOS, Grantee::Member(member(BOB)), ended);
    assert_eq!(hears(&bed, &dora), []);
    assert_eq!(hears(&bed, &bob), []);
    assert_eq!(hears(&bed, &erin), [(DIARY, ours.account())]);

    // Her own company lets Dora go as well. She hears that, and not "you have no spaces".
    let out = Op::MemberRemove {
        member: member(DORA),
    };
    theirs.adds(ALICE, &[], out);
    bed.reads(&theirs);
    let gone = OwnSpaces::MayNot(May::Revoked(WhatRevoked::Member));
    assert_eq!(asks(&bed, &dora, None), gone);
}

/// Alice owns the account and was never let into the photos.
#[test]
fn an_owner_without_a_role_does_not_hear_of_a_space() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&ours, ALICE);
    let alice = bed.credential(&ours, ALICE);
    assert_eq!(hears(&bed, &alice), []);
}

/// Erin is a mail server here, whose credential names no space.
#[test]
fn an_app_hears_the_spaces_of_its_grants() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    let role = AccountRole::Member;
    let mut row = bed
        .fx
        .member_row(ours.account(), member(ERIN), role, MemberState::Active);
    row.kind = MemberKind::App;
    row.app = Some(AppFacts {
        apps: AppScopes::new(b"mail\n".to_vec()).expect("a short name"),
        expires_at: None,
        attestation_policy: None,
    });
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    let mut mail = bed.credential(&ours, ERIN);
    mail.who.device = None;
    mail.reach = Reach::Only(Scopes::new(vec![Scope::AppItself]).expect("one scope"));

    assert_eq!(hears(&bed, &mail), [(DIARY, ours.account())]);
    let to = Grantee::Member(member(ERIN));
    bed.lets_in(&ours, PHOTOS, to, GrantState::Active);
    let both = [(PHOTOS, ours.account()), (DIARY, ours.account())];
    assert_eq!(hears(&bed, &mail), both);
}

/// Somebody who comes back without a device, and somebody without a credential, hear no list. An empty one would look as if the files were gone.
#[test]
fn nobody_hears_an_empty_list_instead_of_no() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&ours, BOB);
    let mut back = bed.credential(&ours, BOB);
    back.who.device = None;
    back.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    let smaller = OwnSpaces::MayNot(May::Smaller);
    assert_eq!(asks(&bed, &back, None), smaller);
    for asker in [Asker::Stranger, Asker::OtherNode] {
        let said = own_spaces(&bed.fx.reg, &bed.teams, &asker, None, bed.now);
        assert_eq!(said, Ok(smaller.clone()));
    }

    let mut late = bed.credential(&ours, BOB);
    late.until = bed.now;
    let expired = OwnSpaces::MayNot(May::Expired);
    assert_eq!(asks(&bed, &late, None), expired);
}

/// Each row that cannot be read is an error, wherever it stands on the way.
#[test]
fn a_store_that_cannot_read_gives_no_list() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    let dora = Asker::Known(Box::new(bed.credential(&theirs, DORA)));
    let whole = own_spaces(&bed.fx.reg, &bed.teams, &dora, None, bed.now).expect("it answers");
    let mut failed = 0;
    for nth in 1.. {
        let rows = FaultyRead::new(&bed.fx.reg, nth);
        match own_spaces(&rows, &bed.teams, &dora, None, bed.now) {
            Err(_) => failed += 1,
            Ok(said) => {
                assert_eq!(
                    said, whole,
                    "read {nth} failed, and the list is another one"
                );
                break;
            }
        }
    }
    assert!(failed > 5, "only {failed} reads");
}

/// Bob is in 1,001 folders of his company. The last one is archived.
#[test]
fn a_long_list_comes_in_parts() {
    let ours = alices();
    let mut bed = Bed::new(&[&ours]);
    bed.has_rows(&ours, BOB);
    let most = u16::try_from(SPACES_MOST).expect("a small number");
    let folder = |n: u16| {
        let mut id = [0x30; 16];
        id[..2].copy_from_slice(&n.to_be_bytes());
        SpaceId::from_bytes(id)
    };
    for n in 0..=most {
        bed.has_folder(&ours, folder(n));
        let to = Grantee::Member(member(BOB));
        bed.lets_in(&ours, folder(n), to, GrantState::Active);
    }
    bed.is_archived(&ours, folder(most));
    let bob = bed.credential(&ours, BOB);

    let OwnSpaces::Part { spaces, rest } = asks(&bed, &bob, None) else {
        panic!("Bob may ask");
    };
    assert_eq!(spaces.len(), usize::from(most));
    assert!(spaces.iter().all(|own| own.state == SpaceIs::InUse));
    let last = spaces.last().map(|own| own.space);
    assert_eq!(last, Some(folder(most - 1)));
    let after = goes_on_at(rest);
    assert!(folder(most - 1) <= after && after < folder(most));
    let one = OwnSpace {
        space: folder(most),
        account: ours.account(),
        state: SpaceIs::Archived { since: bed.now },
    };
    let the_last_part = OwnSpaces::Part {
        spaces: vec![one],
        rest: SpacesRest::End,
    };
    assert_eq!(asks(&bed, &bob, Some(after)), the_last_part);
}

/// The number that the next question names.
fn goes_on_at(rest: SpacesRest) -> SpaceId {
    match rest {
        SpacesRest::More { after } => after,
        SpacesRest::End => panic!("there is more"),
    }
}

/// Bob is in one of the seven folders of his company, the fifth one. The server stops after every second folder. He hears of all folders in which he has a
/// role, and of no other one, also not by the numbers with which he goes on.
#[test]
fn a_server_stops_after_some_spaces_and_names_none_that_is_not_his() {
    let ours = alices();
    let mut bed = Bed::new(&[&ours]);
    bed.has_rows(&ours, BOB);
    let folder = |n: u8| SpaceId::from_bytes([n; 16]);
    let all = [0x10, 0x11, 0x20, 0x21, 0x30, 0x31, 0x40].map(folder);
    for space in all {
        bed.has_folder(&ours, space);
    }
    let his = folder(0x30);
    let bob = Grantee::Member(member(BOB));
    bed.lets_in(&ours, his, bob, GrantState::Active);
    let bob = Asker::Known(Box::new(bed.credential(&ours, BOB)));

    let most = PartMost {
        found: 1_000,
        looked_at: 2,
    };
    let (mut heard, mut parts, mut after) = (Vec::new(), 0, None);
    loop {
        let walk = Walk::behind(after, most);
        let part = part_of_his(&bed.fx.reg, &bed.teams, &bob, walk, bed.now);
        let Ok(OwnSpaces::Part { spaces, rest }) = part else {
            panic!("Bob may ask");
        };
        heard.extend(spaces.iter().map(|own| own.space));
        parts += 1;
        let SpacesRest::More { after: next } = rest else {
            break;
        };
        assert!(!all.contains(&next), "it is the number of a folder");
        let looked_at = all.iter().filter(|space| **space < next).count();
        assert_eq!(looked_at, 2 * parts, "each folder is looked at once");
        after = Some(next);
    }
    assert_eq!((heard, parts), (vec![his], 4));
}

/// Two folders whose numbers stand directly beside each other. There is no number between them, so the first one is said again, and the second one comes in
/// the next part.
#[test]
fn the_next_question_goes_on_directly_behind_the_last_space() {
    for (lower, higher, middle) in [
        (4, 5, 4),
        (4, 6, 5),
        (4, 7, 5),
        (0, u128::MAX, u128::MAX / 2),
    ] {
        let [lower, higher, middle] =
            [lower, higher, middle].map(|n: u128| SpaceId::from_bytes(n.to_be_bytes()));
        assert_eq!(between(lower, higher), middle);
    }
}

/// The space with the highest number there is. Behind it there is no other one to ask for.
#[test]
fn the_highest_number_ends_the_list() {
    let ours: Company = alices();
    let mut bed = Bed::new(&[&ours]);
    let highest = SpaceId::from_bytes([0xff; 16]);
    bed.has_folder(&ours, highest);
    bed.lets_in(
        &ours,
        highest,
        Grantee::Group(group(EUROPE)),
        GrantState::Active,
    );
    bed.has_rows(&ours, CARL);
    let carl = bed.credential(&ours, CARL);
    assert_eq!(hears(&bed, &carl), [(highest, ours.account())]);
    let none = OwnSpaces::Part {
        spaces: Vec::new(),
        rest: SpacesRest::End,
    };
    assert_eq!(asks(&bed, &carl, Some(highest)), none);
}
