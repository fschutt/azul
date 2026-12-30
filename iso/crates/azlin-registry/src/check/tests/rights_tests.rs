//! Who may do what.

use azlin_contract::native::Right;
use azlin_creds::{AppPerms, AppScope, Scope, Scopes};
use azlin_regbase::{AccountId, AccountRole, DayStart, MemberId, MemberKind, PolicyEpoch, SpaceId};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_spaces::{GrantRole, GrantState};
use azlin_wire::refuse::WhatRevoked;

use super::bed::{
    at, device, is_yes, member, person, Bed, ACCOUNT, ANNA, BOB, CARL, DIARY, DORA, ELSEWHERE,
    GUEST, NOW, PHOTOS,
};
use crate::check::{About, Asker, May, Places, Reach, Yes};
use crate::dispatch::origin::ServiceKey;
use crate::rows::{
    AccountState, AppFacts, AppScopes, DeviceState, MemberState, RevocationRow, RevocationSubject,
    RevokeReason,
};
use crate::store::{Change, MemRegistry, RegistryRead};
use crate::testkit::{CountingRead, FaultyRead};

/// What somebody hears about the photos when he wants to read, to change and to manage.
fn photos(bed: &Bed, n: u8) -> [May; 3] {
    [Right::Read, Right::Change, Right::Manage].map(|right| {
        match bed.hears(n, right, About::Space(PHOTOS)) {
            // what stands in the yes has a test of its own
            May::Yes(_) => May::Yes(NOBODYS),
            other => other,
        }
    })
}

const NOBODYS: Yes = Yes {
    owner: None,
    space: None,
    places: Places {
        team: None,
        space: None,
    },
};

const YES: May = May::Yes(NOBODYS);

#[test]
fn a_role_in_a_space_says_what_somebody_may_do_there() {
    let bed = Bed::new();
    assert_eq!(photos(&bed, ANNA), [YES, YES, YES]);
    assert_eq!(photos(&bed, BOB), [YES, YES, May::Smaller]);
    assert_eq!(photos(&bed, CARL), [YES, May::Smaller, May::Smaller]);
    assert_eq!(photos(&bed, DORA), [May::Never, May::Never, May::Never]);
    // the guest of another account, by a grant for him alone
    assert_eq!(photos(&bed, GUEST), [YES, May::Smaller, May::Smaller]);
}

#[test]
fn a_yes_says_whose_space_it_is_and_how_far_the_lists_were_read() {
    let bed = Bed::new();
    let May::Yes(yes) = bed.hears(GUEST, Right::Read, About::Space(PHOTOS)) else {
        panic!("the guest reads the photos");
    };
    assert_eq!(yes.owner, Some(ACCOUNT), "not the account of the guest");
    assert_eq!(yes.space, Some(PHOTOS));
    assert_eq!(yes.places.team, Some(bed.place(ELSEWHERE)));
    assert_eq!(
        yes.places.space.map(|place| place.seq),
        Some(ChainSeq::new(3))
    );
}

#[test]
fn a_space_that_is_not_there_sounds_like_one_of_somebody_else() {
    let bed = Bed::new();
    let nowhere = SpaceId::from_bytes([0xee; 16]);
    for right in [Right::Own, Right::Read, Right::Change, Right::Manage] {
        let there = bed.hears(DORA, right, About::Space(PHOTOS));
        assert_eq!(there, May::Never, "{right:?}");
        assert_eq!(bed.hears(DORA, right, About::Space(nowhere)), there);
    }
}

#[test]
fn whoever_lost_his_grant_hears_that_it_ended() {
    let mut bed = Bed::new();
    bed.grant_is(PHOTOS, person(CARL), GrantRole::Viewer, GrantState::Revoked);
    assert_eq!(photos(&bed, CARL), [May::Ended, May::Ended, May::Ended]);
}

#[test]
fn the_rights_of_a_group_end_with_the_entry_that_takes_somebody_out_of_it() {
    let mut bed = Bed::new();
    bed.in_sales(BOB, false);
    assert!(!is_yes(&bed.hears(BOB, Right::Read, About::Space(PHOTOS))));
}

#[test]
fn whoever_was_taken_out_of_the_team_hears_it_before_the_rows_are_written() {
    let mut bed = Bed::new();
    bed.leaves(CARL);
    let row = bed.fx.reg.member(&ACCOUNT, &member(CARL));
    let row = row.expect("the store answers").expect("a row");
    assert_eq!(row.state, MemberState::Active, "the row is older");
    for about in [About::Account, About::Space(PHOTOS), About::Space(DIARY)] {
        assert_eq!(
            bed.hears(CARL, Right::Own, about),
            May::Revoked(WhatRevoked::Member)
        );
    }
}

#[test]
fn a_row_that_is_stricter_than_the_log_counts() {
    let mut bed = Bed::new();
    let fx = &mut bed.fx;
    let suspended = fx.member_row(
        ACCOUNT,
        member(CARL),
        AccountRole::Member,
        MemberState::Suspended,
    );
    let taken_out = fx.device_row(ACCOUNT, member(BOB), device(BOB), DeviceState::Revoked);
    fx.reg
        .seed(&[Change::PutMember(suspended), Change::PutDevice(taken_out)]);
    let space = About::Space(PHOTOS);
    assert_eq!(
        bed.hears(CARL, Right::Read, space.clone()),
        May::Revoked(WhatRevoked::Member)
    );
    assert_eq!(
        bed.hears(BOB, Right::Read, space),
        May::Revoked(WhatRevoked::Device)
    );
}

#[test]
fn one_credential_can_be_taken_back() {
    let mut bed = Bed::new();
    let known = bed.known(CARL);
    bed.fx.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::CredentialNonce(known.nonce),
        at: DayStart::of(at(0)),
        reason: RevokeReason::VARIANTS[0],
        prune_after: None,
    })]);
    let mut another = known.clone();
    another.nonce = azlin_regbase::CredentialNonce::from_bytes([0x77; 16]);
    let space = About::Space(PHOTOS);
    assert_eq!(
        bed.with(known, Right::Read, space.clone()),
        May::Revoked(WhatRevoked::Credential)
    );
    assert!(is_yes(&bed.with(another, Right::Read, space)));
}

#[test]
fn a_server_that_has_not_read_as_far_as_the_credential_says_so() {
    let bed = Bed::new();
    let space = || About::Space(PHOTOS);
    let place = bed.place(ACCOUNT);

    let mut newer = bed.known(CARL);
    newer.place.seq = place.seq.next().expect("a short log");
    assert_eq!(bed.with(newer, Right::Read, space()), May::Behind);

    let mut after_a_restore = bed.known(CARL);
    after_a_restore.place.restores = RestoreEpoch::new(1);
    assert_eq!(bed.with(after_a_restore, Right::Read, space()), May::Behind);

    // the same number with another entry: that log is not the one of this account any more
    let mut another = bed.known(CARL);
    another.place.hash = Hash48::from_bytes([0xcc; 48]);
    assert_eq!(bed.with(another, Right::Read, space()), May::Expired);

    let mut bed = bed;
    let older = bed.known(CARL);
    bed.in_sales(DORA, true);
    assert!(is_yes(&bed.with(older, Right::Read, space())));
}

#[test]
fn a_credential_ends_with_its_time_and_with_the_rules() {
    let mut bed = Bed::new();
    let space = || About::Space(PHOTOS);
    let mut over = bed.known(CARL);
    over.until = at(NOW);
    assert_eq!(bed.with(over, Right::Read, space()), May::Expired);

    let mut newer = bed.known(CARL);
    newer.rules = PolicyEpoch::new(2);
    assert_eq!(bed.with(newer.clone(), Right::Read, space()), May::Behind);

    let set = |bed: &mut Bed, edit: &dyn Fn(&mut crate::rows::AccountRow)| {
        assert!(bed.fx.set_account(ACCOUNT, |row| edit(row)));
    };
    set(&mut bed, &|row| row.policy_epoch = PolicyEpoch::new(2));
    assert_eq!(bed.hears(CARL, Right::Read, space()), May::Expired);
    assert!(is_yes(&bed.with(newer.clone(), Right::Read, space())));

    // an unpaid account changes nobody's right, a locked one lets nobody in
    set(&mut bed, &|row| row.state = AccountState::ReadOnly);
    assert!(is_yes(&bed.with(newer.clone(), Right::Read, space())));
    set(&mut bed, &|row| row.state = AccountState::Locked);
    assert_eq!(bed.with(newer, Right::Read, space()), May::Expired);
}

#[test]
fn an_archived_space_is_read_and_not_changed() {
    let mut bed = Bed::new();
    bed.space(PHOTOS, Some(NOW + 1));
    assert_eq!(photos(&bed, ANNA), [YES, YES, YES], "tomorrow");
    bed.space(PHOTOS, Some(NOW));
    assert_eq!(photos(&bed, ANNA), [YES, May::Smaller, May::Smaller]);
}

#[test]
fn an_owner_signs_about_a_space_that_he_does_not_read() {
    let bed = Bed::new();
    let diary = || About::Space(DIARY);
    assert_eq!(bed.hears(ANNA, Right::Read, diary()), May::Never);
    assert!(is_yes(&bed.hears(ANNA, Right::Signed, diary())));
    assert_eq!(bed.hears(DORA, Right::Signed, diary()), May::Never);
    // the first entry of a new space
    let new = About::Space(SpaceId::from_bytes([0xee; 16]));
    assert!(is_yes(&bed.hears(DORA, Right::Signed, new)));
    // the owner of another account is nobody here
    assert_eq!(bed.hears(GUEST, Right::Signed, diary()), May::Never);
}

#[test]
fn an_app_needs_the_space_in_its_credential_and_a_grant() {
    let mut bed = Bed::new();
    // Dora is an app here. She may write into the photos, and her credential names less.
    let mut row = bed.fx.member_row(
        ACCOUNT,
        member(DORA),
        AccountRole::Member,
        MemberState::Active,
    );
    row.kind = MemberKind::App;
    row.app = Some(AppFacts {
        apps: AppScopes::new(b"ci\n".to_vec()).expect("a short name"),
        expires_at: Some(DayStart::of(at(NOW))),
        attestation_policy: None,
    });
    bed.fx.reg.seed(&[Change::PutMember(row.clone())]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Editor);
    bed.grant(DIARY, person(DORA), GrantRole::Editor);
    let app = |bed: &Bed, space, perms| {
        let mut known = bed.known(DORA);
        known.who.device = None;
        let scope = Scope::App(AppScope { space, perms });
        known.reach = Reach::Only(Scopes::new(vec![scope]).expect("one scope"));
        known
    };
    let reads = app(&bed, PHOTOS, AppPerms::READ);
    let writes = app(&bed, PHOTOS, AppPerms::READ.union(AppPerms::WRITE));
    let photos = || About::Space(PHOTOS);
    assert!(is_yes(&bed.with(reads.clone(), Right::Read, photos())));
    assert_eq!(bed.with(reads, Right::Change, photos()), May::Smaller);
    assert!(is_yes(&bed.with(writes.clone(), Right::Change, photos())));
    let diary = About::Space(DIARY);
    assert_eq!(bed.with(writes.clone(), Right::Read, diary), May::Smaller);

    let managing = app(&bed, PHOTOS, AppPerms::MANAGE);
    assert_eq!(bed.with(managing, Right::Manage, photos()), May::Smaller);

    if let Some(facts) = &mut row.app {
        facts.expires_at = DayStart::of(at(0))
            .start()
            .checked_sub(azlin_keys::Span::days(1))
            .map(DayStart::of);
    }
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    assert_eq!(bed.with(writes, Right::Read, photos()), May::Expired);
}

#[test]
fn whoever_comes_back_without_a_device_does_only_that() {
    let bed = Bed::new();
    let mut back = bed.known(CARL);
    back.who.device = None;
    back.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    assert!(is_yes(&bed.with(
        back.clone(),
        Right::Recovering,
        About::Account
    )));
    for right in [
        Right::Own,
        Right::Member,
        Right::Read,
        Right::Open,
        Right::Change,
        Right::Append,
        Right::Manage,
        Right::Signed,
        Right::OwnUpload,
    ] {
        let heard = bed.with(back.clone(), right, About::Space(DIARY));
        assert_eq!(heard, May::Smaller, "{right:?}");
    }
    assert_eq!(
        bed.hears(CARL, Right::Recovering, About::Account),
        May::Smaller,
        "a device has no need to come back"
    );
}

#[test]
fn a_credential_without_a_device_and_without_a_limit_opens_nothing() {
    let bed = Bed::new();
    let mut strange = bed.known(ANNA);
    strange.who.device = None;
    assert_eq!(
        bed.with(strange, Right::Read, About::Space(PHOTOS)),
        May::Never
    );
}

#[test]
fn a_stranger_and_a_service_have_the_rights_that_are_named_for_them() {
    let bed = Bed::new();
    let payments = Asker::Service(ServiceKey::Payments);
    for right in Right::ALL.iter().copied() {
        let hears = |asker: Asker| is_yes(&bed.may_as(asker, right, About::Account));
        assert_eq!(hears(Asker::Stranger), right == Right::Anybody, "{right:?}");
        assert_eq!(
            hears(payments.clone()),
            matches!(right, Right::Anybody | Right::Service),
            "{right:?}"
        );
        assert_eq!(
            hears(Asker::OtherNode),
            matches!(right, Right::Anybody | Right::OtherNode),
            "{right:?}"
        );
    }
    let anna = Asker::Known(Box::new(bed.known(ANNA)));
    for right in [Right::Service, Right::OtherNode] {
        assert_eq!(
            bed.may_as(anna.clone(), right, About::Account),
            May::Smaller
        );
    }
}

#[test]
fn somebody_joins_with_an_open_invitation_or_with_a_new_account() {
    let mut bed = Bed::new();
    let new = MemberId::from_bytes([6; 16]);
    let row = bed
        .fx
        .member_row(ACCOUNT, new, AccountRole::Member, MemberState::Invited);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    let joins = |about| bed.may_as(Asker::Stranger, Right::Joining, about);
    let invited = |member| About::Invitation {
        account: ACCOUNT,
        member,
    };
    let May::Yes(yes) = joins(invited(new)) else {
        panic!("the invitation is open");
    };
    assert_eq!(yes.places.team, Some(bed.place(ACCOUNT)));
    assert_eq!(joins(invited(member(BOB))), May::Ended, "he has used it");
    let nobody = MemberId::from_bytes([0xee; 16]);
    assert_eq!(joins(invited(nobody)), May::Never);

    let nowhere = AccountId::from_bytes([0xee; 16]);
    assert!(is_yes(&joins(About::NewAccount(nowhere))));
    assert_eq!(joins(About::NewAccount(ACCOUNT)), May::Ended);
    assert_eq!(joins(About::Account), May::Smaller);
}

#[test]
fn a_row_that_cannot_be_read_is_never_an_answer() {
    let bed = Bed::new();
    let ask = |view: &FaultyRead<&MemRegistry>| {
        let bob = Asker::Known(Box::new(bed.known(BOB)));
        bed.answer(view, bob, Right::Change, About::Space(PHOTOS))
    };
    let whole = FaultyRead::new(&bed.fx.reg, usize::MAX);
    assert!(ask(&whole).is_ok_and(|may| is_yes(&may)));
    for nth in 1..=whole.calls() {
        let failing = FaultyRead::new(&bed.fx.reg, nth);
        assert!(ask(&failing).is_err(), "read {nth} failed");
    }
}

#[test]
fn a_right_costs_a_few_reads() {
    // It is asked for each message, and once more by the leader for each change.
    let bed = Bed::new();
    let counting = CountingRead::new(&bed.fx.reg);
    let bob = Asker::Known(Box::new(bed.known(BOB)));
    let heard = bed.answer(&counting, bob, Right::Change, About::Space(PHOTOS));
    assert!(heard.is_ok_and(|may| is_yes(&may)));
    let counts = counting.counts();
    assert!(counting.total() <= 10, "{counts:?}");
    assert!(
        !counts.keys().any(|method| method.ends_with("_page")),
        "no list is read: {counts:?}"
    );
}
