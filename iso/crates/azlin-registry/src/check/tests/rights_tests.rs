//! Who may do what.

use azlin_cluster_map::fixture::{even, grid, map_key, pay_at};
use azlin_cluster_map::map::{FreeAccount, Rule, SignUp};
use azlin_contract::native::Right;
use azlin_contract::ReadOnlyWhy;
use azlin_creds::{AppPerms, AppScope, Scope, Scopes};
use azlin_erasure::{Erased, Erasing, Kept, OncePart, Stage};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, CredentialNonce, DayStart, DeviceId, KeyEpoch, MemberId,
    MemberKind, MetaGroupId, PolicyEpoch, SignedBytes, SpaceId,
};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_spaces::{GrantRole, GrantState};
use azlin_teamlog::EntitlementVersion;
use azlin_wire::refuse::WhatRevoked;

use super::bed::{
    account, at, device, elsewhere, is_yes, member, person, Bed, ANNA, BOB, CARL, DIARY, DORA,
    EMIL, GUEST, NOW, PHOTOS,
};
use crate::check::{About, Asker, Known, May, Places, Reach, SignedWith, Yes};
use crate::cluster_rows::{RevokedKeys, TakenMap};
use crate::erase_rows::EraseRow;
use crate::rows::{
    AccountDoor, AccountRow, AccountState, AppFacts, AppScopes, DeviceRow, DeviceState, Holds,
    InvitationRow, LastGiven, LostCredential, MemberRow, MemberState, RevocationRow,
    RevocationSubject, RevokeReason,
};
use crate::store::{Change, MemRegistry, RegistryRead};
use crate::testkit::{CountingRead, FaultyRead, FIRST_KEY};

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
    assert_eq!(yes.owner, Some(account()), "not the account of the guest");
    assert_eq!(yes.space, Some(PHOTOS));
    assert_eq!(yes.places.team, Some(bed.place(elsewhere())));
    assert_eq!(
        yes.places.space.map(|place| place.seq),
        Some(ChainSeq::new(3))
    );
}

#[test]
fn a_space_that_is_not_there_sounds_like_one_of_somebody_else() {
    let bed = Bed::new();
    let nowhere = SpaceId::from_bytes([0xee; 16]);
    for right in [
        Right::Own,
        Right::Read,
        Right::Change,
        Right::Manage,
        Right::Signed,
    ] {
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
    let row = bed.fx.reg.member(&account(), &member(CARL));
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
        account(),
        member(CARL),
        AccountRole::Member,
        MemberState::Suspended,
    );
    let taken_out = fx.device_row(account(), member(BOB), device(BOB), DeviceState::Revoked);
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

/// Carl leaves his phone on the train and takes it out from his laptop. What the phone signed in with ends with it, and the laptop goes
/// on with its own.
#[test]
fn what_a_phone_signed_in_with_ends_with_the_phone() {
    let mut bed = Bed::new();
    let phone = bed.gets_a_phone(CARL, CARL);
    let laptop = bed.known(CARL);
    let mut on_the_phone = laptop.clone();
    on_the_phone.who.device = Some(phone);
    on_the_phone.nonce = CredentialNonce::from_bytes([0x77; 16]);
    let reads =
        |bed: &Bed, known: &Known| bed.with(known.clone(), Right::Read, About::Space(PHOTOS));
    assert!(is_yes(&reads(&bed, &on_the_phone)));
    bed.device_is(CARL, phone, DeviceState::Revoked);
    assert_eq!(
        reads(&bed, &on_the_phone),
        May::Revoked(WhatRevoked::Device)
    );
    assert!(is_yes(&reads(&bed, &laptop)));
}

#[test]
fn a_server_that_has_not_read_as_far_as_the_credential_says_so() {
    let bed = Bed::new();
    let space = || About::Space(PHOTOS);
    let place = bed.place(account());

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
        assert!(bed.fx.set_account(account(), |row| edit(row)));
    };
    set(&mut bed, &|row| row.policy_epoch = PolicyEpoch::new(2));
    assert_eq!(bed.hears(CARL, Right::Read, space()), May::Expired);
    assert!(is_yes(&bed.with(newer.clone(), Right::Read, space())));

    // an unpaid account changes nobody's right, a locked one lets nobody read
    set(&mut bed, &|row| row.state = AccountState::ReadOnly);
    assert!(is_yes(&bed.with(newer.clone(), Right::Read, space())));
    set(&mut bed, &|row| row.state = AccountState::Locked);
    assert_eq!(bed.with(newer, Right::Read, space()), May::Expired);
}

/// Emil has not paid for years, and the operator has marked his account as archived. He still deletes it, or stops that. No file comes out,
/// also not in the space of somebody else, and nobody else of the account does anything.
#[test]
fn a_shut_account_is_only_ended() {
    let mut bed = Bed::new();
    let rights = [
        Right::Own,
        Right::Member,
        Right::Read,
        Right::Open,
        Right::Change,
        Right::Append,
        Right::Manage,
        Right::Signed,
        Right::OwnUpload,
        Right::Recovering,
    ];
    let abouts = || [About::Account, About::Space(PHOTOS), About::Members(PHOTOS)];
    let mut paper = bed.known(ANNA);
    paper.who.device = None;
    paper.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    let mut of_an_app = bed.known(ANNA);
    of_an_app.reach = Reach::Only(Scopes::new(vec![Scope::AppItself]).expect("one scope"));

    let shuts: [fn(&mut AccountRow); 3] = [
        |row| row.state = AccountState::Archived,
        |row| {
            row.state = AccountState::Deleting;
            row.holds = Holds::empty().with(ReadOnlyWhy::Archived).expect("a mark");
        },
        |row| row.ban_until = Some(DayStart::of(at(NOW))),
    ];
    let open = bed.fx.reg.account(&account()).expect("the store answers");
    let open = open.expect("the account of Anna");
    for (which, shut) in shuts.into_iter().enumerate() {
        assert!(bed.fx.set_account(account(), |row| {
            *row = open.clone();
            shut(row);
        }));
        for right in rights {
            for about in abouts() {
                let heard = bed.hears(ANNA, right, about.clone());
                let ends_it = match right {
                    Right::Member => true,
                    Right::Signed => about == About::Account,
                    _ => false,
                };
                let what = format!("{which}: {right:?}, {about:?}: {heard:?}");
                if ends_it {
                    let May::Yes(yes) = heard else {
                        panic!("{what}");
                    };
                    assert_eq!((yes.owner, yes.space), (Some(account()), None), "{what}");
                } else {
                    assert_eq!(heard, May::Expired, "{what}");
                }
                for known in [bed.known(BOB), bed.known(CARL), of_an_app.clone()] {
                    let heard = bed.with(known, right, about.clone());
                    assert_eq!(heard, May::Expired, "{what}");
                }
            }
        }
        let back = bed.with(paper.clone(), Right::Recovering, About::Account);
        assert!(is_yes(&back), "{which}: {back:?}");
        let photos = bed.with(paper.clone(), Right::Read, About::Space(PHOTOS));
        assert_eq!(photos, May::Expired, "{which}");
    }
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
    // the owner of another account is nobody here
    assert_eq!(bed.hears(GUEST, Right::Signed, diary()), May::Never);
}

#[test]
fn a_new_space_begins_in_the_account_of_whoever_makes_it() {
    let mut bed = Bed::new();
    let new = SpaceId::from_bytes([0xee; 16]);
    let May::Yes(yes) = bed.hears(DORA, Right::Signed, About::NewSpace(new)) else {
        panic!("everybody may make a space");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), Some(new)));
    // The answer got lost, and the device sends the same entry again. The space is there by now.
    let photos = || About::NewSpace(PHOTOS);
    let May::Yes(yes) = bed.hears(ANNA, Right::Signed, photos()) else {
        panic!("she manages the photos");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), Some(PHOTOS)));
    // somebody else who draws the same number hears what he hears about any space of others
    assert_eq!(bed.hears(DORA, Right::Signed, photos()), May::Never);
    // only the first entry is about a new space
    for right in [Right::Read, Right::Change, Right::Manage, Right::Own] {
        assert_eq!(bed.hears(ANNA, right, photos()), May::Smaller, "{right:?}");
    }
    // an app needs the number of the new space in its credential
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    let begins = |known| bed.with(known, Right::Signed, About::NewSpace(new));
    assert!(is_yes(&begins(app(&bed, new, AppPerms::MANAGE))));
    assert_eq!(
        begins(app(&bed, PHOTOS, AppPerms::MANAGE)),
        May::Smaller,
        "it names another space"
    );
}

/// Bob has left the company, and he was the only manager of "sales". Anna owns the account and was never in
/// "sales". She has to see who is in it before she can take somebody out.
#[test]
fn an_owner_reads_the_lists_of_a_space_and_not_its_files() {
    let mut bed = Bed::new();
    let members = || (Right::Read, About::Members(DIARY));
    let orders = || (Right::Manage, About::Orders(DIARY));
    for (right, about) in [members(), orders()] {
        let May::Yes(yes) = bed.hears(ANNA, right, about.clone()) else {
            panic!("the owner of the account: {about:?}");
        };
        assert_eq!((yes.owner, yes.space), (Some(account()), Some(DIARY)));
        assert!(is_yes(&bed.hears(CARL, right, about.clone())), "a manager");
        assert_eq!(bed.hears(DORA, right, about.clone()), May::Never);
        assert_eq!(bed.hears(GUEST, right, about), May::Never, "another owner");
    }
    for right in [Right::Read, Right::Open, Right::Change, Right::Manage] {
        let files = bed.hears(ANNA, right, About::Space(DIARY));
        assert_eq!(files, May::Never, "{right:?}");
    }
    // whoever reads the files may see who is there, and only a manager sees the orders
    let hears = |n, right, about| bed.hears(n, right, about);
    assert!(is_yes(&hears(CARL, Right::Read, About::Members(PHOTOS))));
    let orders = hears(CARL, Right::Manage, About::Orders(PHOTOS));
    assert_eq!(orders, May::Smaller);
    // each list has one right
    for (right, about) in [
        (Right::Manage, About::Members(DIARY)),
        (Right::Change, About::Members(DIARY)),
    ] {
        assert_eq!(bed.hears(ANNA, right, about), May::Never, "{right:?}");
    }
    // an app of the account has what its grants say, and no more because an owner made it
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    let known = app(&bed, DIARY, AppPerms::READ.union(AppPerms::MANAGE));
    let (right, about) = members();
    assert_eq!(bed.with(known, right, about), May::Never);
}

/// Dora as an app instead of a person.
fn an_app(bed: &Bed) -> MemberRow {
    let mut row = bed.fx.member_row(
        account(),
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
    row
}

/// The credential of this app, for one space.
fn app(bed: &Bed, space: SpaceId, perms: AppPerms) -> Known {
    let mut known = bed.known(DORA);
    known.who.device = None;
    let scope = Scope::App(AppScope { space, perms });
    known.reach = Reach::Only(Scopes::new(vec![scope]).expect("one scope"));
    known
}

/// What the credential of an app lets it do, when its grant would allow everything. A server asks this for
/// each message, so the table is what a customer reads when he makes such a credential.
#[test]
fn what_the_credential_of_an_app_gives_by_itself() {
    let mut bed = Bed::new();
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Manager);
    let (read, write, manage) = (AppPerms::READ, AppPerms::WRITE, AppPerms::MANAGE);
    let all = read.union(write).union(manage);
    // read, open, change, append, manage, own
    for (perms, expected) in [
        (read, [true, true, false, false, false, true]),
        // whoever makes a new state of a file has to know the old one
        (write, [false, false, false, false, false, true]),
        (read.union(write), [true, true, true, true, false, true]),
        (manage, [false, false, false, false, true, true]),
        (all, [true, true, true, true, true, true]),
    ] {
        let heard = [
            Right::Read,
            Right::Open,
            Right::Change,
            Right::Append,
            Right::Manage,
            Right::Own,
        ]
        .map(|right| is_yes(&bed.with(app(&bed, PHOTOS, perms), right, About::Space(PHOTOS))));
        assert_eq!(heard, expected, "{perms:?}");
        let other = bed.with(app(&bed, DIARY, perms), Right::Read, About::Space(PHOTOS));
        assert_eq!(other, May::Smaller, "{perms:?}");
    }
    // the team log and the way back are for people
    for right in [Right::Member, Right::Recovering] {
        let heard = bed.with(app(&bed, PHOTOS, all), right, About::Account);
        assert_eq!(heard, May::Smaller, "{right:?}");
    }
}

#[test]
fn an_app_needs_the_space_in_its_credential_and_a_grant() {
    let mut bed = Bed::new();
    // Dora is an app here. She may write into the photos, and her credential names less.
    let mut row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row.clone())]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Editor);
    bed.grant(DIARY, person(DORA), GrantRole::Editor);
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

/// Dora is a mail server here. Her credential names no space, it says "an app, and it may do what its grants say".
fn by_her_grants(bed: &Bed) -> Known {
    let mut known = bed.known(DORA);
    known.who.device = None;
    known.reach = Reach::Only(Scopes::new(vec![Scope::AppItself]).expect("one scope"));
    known
}

#[test]
fn an_app_does_what_its_grants_say_now() {
    let mut bed = Bed::new();
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    let known = by_her_grants(&bed);
    let hears = |bed: &Bed| {
        [Right::Read, Right::Change, Right::Manage].map(|right| {
            match bed.with(known.clone(), right, About::Space(PHOTOS)) {
                May::Yes(_) => YES,
                other => other,
            }
        })
    };
    assert_eq!(hears(&bed), [May::Never, May::Never, May::Never]);
    // the same credential all the time, and each change counts at once
    for (role, expected) in [
        (GrantRole::Viewer, [YES, May::Smaller, May::Smaller]),
        (GrantRole::Editor, [YES, YES, May::Smaller]),
        (GrantRole::Manager, [YES, YES, YES]),
    ] {
        bed.grant(PHOTOS, person(DORA), role);
        assert_eq!(hears(&bed), expected, "{role:?}");
    }
    bed.grant_is(
        PHOTOS,
        person(DORA),
        GrantRole::Manager,
        GrantState::Revoked,
    );
    assert_eq!(hears(&bed), [May::Ended, May::Ended, May::Ended]);
}

#[test]
fn an_app_reads_no_team_log() {
    let mut bed = Bed::new();
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Manager);
    for right in [Right::Member, Right::Recovering] {
        let heard = bed.with(by_her_grants(&bed), right, About::Account);
        assert_eq!(heard, May::Smaller, "{right:?}");
    }
}

/// A leader that somebody took over gives Dora, a person, the credential of an app.
#[test]
fn the_word_for_an_app_opens_nothing_for_a_person() {
    let mut bed = Bed::new();
    bed.grant(PHOTOS, person(DORA), GrantRole::Manager);
    let photos = About::Space(PHOTOS);
    assert!(is_yes(&bed.hears(DORA, Right::Read, photos.clone())));
    for (right, about) in [
        (Right::Read, photos.clone()),
        (Right::Manage, photos),
        (Right::Own, About::Account),
        (Right::Member, About::Account),
    ] {
        let heard = bed.with(by_her_grants(&bed), right, about);
        assert_eq!(heard, May::Never, "{right:?}");
    }
}

/// Nobody can have given an app a grant for a space that is not there. RED when the yes of its credential is taken for one: then every
/// mail server makes new spaces in the account.
#[test]
fn an_app_begins_no_space_by_its_grants() {
    let mut bed = Bed::new();
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Manager);
    let new = SpaceId::from_bytes([0x77; 16]);
    let begins = |known| bed.with(known, Right::Signed, About::NewSpace(new));
    assert_eq!(begins(by_her_grants(&bed)), May::Smaller);
    // a credential that names the new space was made for this
    assert!(is_yes(&begins(app(&bed, new, AppPerms::MANAGE))));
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

/// A paper that the payments service or the operator signed proves itself. So whoever brings it is heard, and
/// the order looks at the signature.
#[test]
fn a_stranger_has_the_rights_that_need_nobody() {
    let bed = Bed::new();
    for right in Right::ALL.iter().copied() {
        let hears = |asker: Asker| is_yes(&bed.may_as(asker, right, About::Account));
        assert_eq!(
            hears(Asker::Stranger),
            matches!(right, Right::Anybody | Right::Service),
            "{right:?}"
        );
        assert_eq!(
            hears(Asker::OtherNode),
            matches!(right, Right::Anybody | Right::Service | Right::OtherNode),
            "{right:?}"
        );
    }
    let anna = Asker::Known(Box::new(bed.known(ANNA)));
    let hears = |right| bed.may_as(anna.clone(), right, About::Account);
    assert!(is_yes(&hears(Right::Service)));
    assert_eq!(hears(Right::OtherNode), May::Smaller);
}

#[test]
fn whoever_was_invited_sends_his_first_entry() {
    let mut bed = Bed::new();
    bed.invites(EMIL);
    let joins = |bed: &Bed, member| {
        let about = About::Invitation {
            account: account(),
            member,
        };
        bed.may_as(Asker::Stranger, Right::Joining, about)
    };
    let May::Yes(yes) = joins(&bed, member(EMIL)) else {
        panic!("the invitation is open");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), None));
    assert_eq!(yes.places.team, Some(bed.place(account())));

    // The answer to Bob's first entry got lost. He sends it again, and the order finds it in its place.
    assert!(is_yes(&joins(&bed, member(BOB))));
    let nobody = MemberId::from_bytes([0xee; 16]);
    assert_eq!(joins(&bed, nobody), May::Never);
    // a row without an entry in the log is no invitation
    let row = bed
        .fx
        .member_row(account(), nobody, AccountRole::Member, MemberState::Invited);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    assert_eq!(joins(&bed, nobody), May::Never);

    // Taken back before he came: first the row says so, then the log. He hears the same as `nobody`. RED when he hears that
    // the right ended: a stranger with a list of numbers finds out who was in the account once.
    bed.member_is(EMIL, MemberState::Removed);
    assert_eq!(joins(&bed, member(EMIL)), May::Never);
    bed.member_is(BOB, MemberState::Suspended);
    assert_eq!(joins(&bed, member(BOB)), May::Never);
    bed.leaves(CARL);
    assert_eq!(joins(&bed, member(CARL)), May::Never);
}

#[test]
fn a_new_account_begins_when_somebody_has_paid_for_it() {
    let bed = Bed::new();
    let joins = |about| bed.may_as(Asker::Stranger, Right::Joining, about);
    let new = |account| About::NewAccount {
        account,
        voucher: None,
    };
    // The payment has made the row. The account has entries by now, and its first device did not hear that.
    let May::Yes(yes) = joins(new(account())) else {
        panic!("somebody has paid for it");
    };
    assert_eq!((yes.owner, yes.space), (Some(account()), None));
    // a number that somebody drew
    let nowhere = AccountId::from_bytes([0xee; 16]);
    assert_eq!(joins(new(nowhere)), May::Never);
    assert_eq!(joins(About::Account), May::Smaller);
    assert_eq!(joins(About::Space(PHOTOS)), May::Smaller);
}

/// The operator has sent Emil a secret, and the registry has its hash. Emil opens the account with the number that his own device has
/// drawn. That one account comes out of it is a matter of the order (`dispatch/team_log/tests.rs`).
#[test]
fn only_a_secret_that_the_operator_gave_out_opens_the_door() {
    let mut bed = Bed::new();
    let hash = Hash48::from_bytes([0x71; 48]);
    let [emils, another] = [0xe1, 0xe2].map(|n| AccountId::from_bytes([n; 16]));
    let opens = |bed: &Bed, voucher| {
        let about = About::NewAccount {
            account: emils,
            voucher,
        };
        bed.may_as(Asker::Stranger, Right::Joining, about)
    };
    assert_eq!(opens(&bed, Some(hash)), May::Never, "no such row");
    let today = DayStart::of(at(NOW));
    let tomorrow = DayStart::of(at(NOW + 24 * 3_600));
    for (used_by, over_from) in [
        (None, tomorrow),
        // the answer to his first entry was lost, and he sends it again
        (Some(emils), tomorrow),
        // these two hear from the order that the link was used, and that it is over
        (Some(another), tomorrow),
        (None, today),
    ] {
        bed.fx.reg.seed(&[Change::PutInvitation(InvitationRow {
            secret_hash: hash,
            signed: SignedBytes::new(vec![7; 90]).expect("a paper"),
            used_by,
            over_from,
        })]);
        assert!(is_yes(&opens(&bed, Some(hash))));
        assert_eq!(opens(&bed, None), May::Never, "no secret");
        let guessed = Hash48::from_bytes([0x72; 48]);
        assert_eq!(opens(&bed, Some(guessed)), May::Never);
    }
}

/// Emil's device has drawn a number, and nobody has paid for it or invited him.
#[test]
fn without_a_word_of_the_operator_nobody_gets_free_storage() {
    let mut bed = Bed::new();
    let new = || About::NewAccount {
        account: AccountId::from_bytes([0xe1; 16]),
        voucher: None,
    };
    let opens = |bed: &Bed| bed.may_as(Asker::Stranger, Right::Joining, new());
    assert_eq!(opens(&bed), May::Never, "the group has no map yet");
    let free = SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    });
    for (sign_up, may) in [
        (SignUp::Paid, false),
        (SignUp::Invited, false),
        (free, true),
        (SignUp::Invited, false),
    ] {
        let mut map = grid(1, 1, 1, Rule::ONE_SERVER, even);
        map.sign_up = sign_up;
        map.pay_at = pay_at();
        let row = map_key(1).sign(&map).expect("a signature");
        let taken = TakenMap::of(&row, &map, RevokedKeys::default());
        bed.fx.reg.seed(&[Change::PutTakenMap(taken)]);
        assert_eq!(is_yes(&opens(&bed)), may, "{sign_up:?}");
    }
}

/// Anna has deleted her account, and the 14 days are over.
fn is_being_erased(bed: &mut Bed) {
    bed.fx.reg.seed(&[
        Change::PutEraseRow(EraseRow::Line(Erased {
            account: account(),
            paper: EntitlementVersion(7),
            day: DayStart::of(at(NOW)),
        })),
        Change::PutEraseRow(EraseRow::Under(Erasing {
            account: account(),
            stage: Stage::Once(OncePart::Links),
        })),
    ]);
}

#[test]
fn an_account_that_is_erased_is_closed_for_everybody() {
    let mut bed = Bed::new();
    is_being_erased(&mut bed);
    let photos = About::Space(PHOTOS);
    // the answer to his next refresh says that the account is gone
    assert_eq!(bed.hears(BOB, Right::Read, photos.clone()), May::Expired);
    assert_eq!(bed.hears(ANNA, Right::Own, About::Account), May::Expired);
    // the guest has an account of his own, and that one goes on
    assert_eq!(bed.hears(GUEST, Right::Read, photos), May::Never);
    assert!(is_yes(&bed.hears(GUEST, Right::Own, About::Account)));
    // nobody comes in either, although the row of the account is still there
    let new = About::NewAccount {
        account: account(),
        voucher: None,
    };
    let invited = About::Invitation {
        account: account(),
        member: member(CARL),
    };
    for about in [new, invited] {
        let heard = bed.may_as(Asker::Stranger, Right::Joining, about.clone());
        assert_eq!(heard, May::Never, "{about:?}");
    }
}

/// Somebody has stolen Anna's laptop. She has no paper at hand and writes to us, and the operator closes the
/// account. From then on the laptop hears that its credential is over, and so does everybody else of the
/// account. When Anna has found her paper, she comes back with it.
#[test]
fn a_closed_account_gives_the_thief_nothing_more() {
    let mut bed = Bed::new();
    bed.invites(EMIL);
    let row = an_app(&bed);
    bed.fx.reg.seed(&[Change::PutMember(row)]);
    bed.grant(PHOTOS, person(DORA), GrantRole::Viewer);
    let of_the_account = [
        bed.known(ANNA),
        bed.known(BOB),
        app(&bed, PHOTOS, AppPerms::READ),
        by_her_grants(&bed),
    ];
    let mut paper = bed.known(ANNA);
    paper.who.device = None;
    paper.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    let photos = || About::Space(PHOTOS);
    let all_read = |bed: &Bed| {
        let reads = |known: &Known| is_yes(&bed.with(known.clone(), Right::Read, photos()));
        of_the_account.iter().all(reads)
    };
    let joins = |bed: &Bed| {
        let invited = About::Invitation {
            account: account(),
            member: member(EMIL),
        };
        bed.may_as(Asker::Stranger, Right::Joining, invited)
    };
    assert!(all_read(&bed));
    assert!(is_yes(&joins(&bed)));

    bed.the_operator_makes_it(AccountDoor::Closed);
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
        Right::Recovering,
    ] {
        for about in [About::Account, photos()] {
            for known in &of_the_account {
                let heard = bed.with(known.clone(), right, about.clone());
                assert_eq!(heard, May::Expired, "{right:?}, {about:?}");
            }
        }
    }
    // the paper still does what a paper does, and nothing else
    let back = bed.with(paper.clone(), Right::Recovering, About::Account);
    assert!(is_yes(&back), "{back:?}");
    assert_eq!(bed.with(paper, Right::Read, photos()), May::Smaller);
    // The guest has an account of his own. That one goes on, and the photos are gone for him.
    assert_eq!(bed.hears(GUEST, Right::Read, photos()), May::Never);
    assert!(is_yes(&bed.hears(GUEST, Right::Own, About::Account)));
    // nobody comes in with an invitation that the thief has written
    assert_eq!(joins(&bed), May::Never);

    bed.the_operator_makes_it(AccountDoor::Open);
    assert!(
        all_read(&bed) && is_yes(&joins(&bed)),
        "nothing was taken away"
    );
}

/// The company of a guest has written to us, and the operator closes it. The guest works in the photos of
/// Anna, whose account is open.
#[test]
fn a_guest_whose_own_account_is_closed_gets_nothing_elsewhere() {
    let mut bed = Bed::new();
    let reads = |bed: &Bed| bed.hears(GUEST, Right::Read, About::Space(PHOTOS));
    assert!(is_yes(&reads(&bed)));
    bed.the_door_is(elsewhere(), AccountDoor::Closed);
    assert_eq!(reads(&bed), May::Expired);
    assert!(is_yes(&bed.hears(ANNA, Right::Read, About::Space(PHOTOS))));
    bed.the_door_is(elsewhere(), AccountDoor::Open);
    assert!(is_yes(&reads(&bed)), "his grant is still there");
}

/// Somebody has stolen the key of the group with number 1, and has made himself credentials with it. The
/// operator takes this key back. A credential of the next key counts.
#[test]
fn what_a_stolen_key_has_signed_ends_on_an_open_connection_too() {
    let mut bed = Bed::new();
    let next = SignedWith {
        group: MetaGroupId::FIRST,
        epoch: KeyEpoch::new(2),
    };
    let mut paper = bed.known(ANNA);
    paper.who.device = None;
    paper.reach = Reach::Only(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    let reads = |bed: &Bed, signed_with| {
        let known = Known {
            signed_with,
            ..bed.known(ANNA)
        };
        bed.with(known, Right::Read, About::Space(PHOTOS))
    };
    let comes_back = |bed: &Bed| bed.with(paper.clone(), Right::Recovering, About::Account);
    assert!(is_yes(&reads(&bed, FIRST_KEY)) && is_yes(&comes_back(&bed)));

    bed.fx.reg.seed(&[Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::KeyEpoch(FIRST_KEY.group, FIRST_KEY.epoch),
        at: DayStart::of(at(NOW)),
        reason: RevokeReason::Compromised,
        prune_after: Some(DayStart::of(at(NOW + 100_000))),
    })]);
    assert_eq!(reads(&bed, FIRST_KEY), May::Expired);
    assert_eq!(comes_back(&bed), May::Expired);
    assert!(is_yes(&reads(&bed, next)));
    // group 1 has a key with the number 1 too, and nobody has stolen that one
    let elsewhere = SignedWith {
        group: MetaGroupId::new(1),
        ..FIRST_KEY
    };
    assert!(is_yes(&reads(&bed, elsewhere)));
}

#[test]
fn a_space_that_has_to_stay_is_still_read() {
    let mut bed = Bed::new();
    is_being_erased(&mut bed);
    // a court wants to see the photos
    let kept = Kept::by_hold(PHOTOS, at(NOW));
    bed.fx
        .reg
        .seed(&[Change::PutEraseRow(EraseRow::Kept(account(), kept))]);
    for n in [ANNA, BOB, CARL, GUEST] {
        let heard = bed.hears(n, Right::Read, About::Space(PHOTOS));
        assert!(is_yes(&heard), "{n}: {heard:?}");
    }
    // Carl was the manager of the diary.
    let diary = About::Space(DIARY);
    assert_eq!(bed.hears(CARL, Right::Read, diary), May::Never);
}

/// The regular work writes the rows a little behind the log. Until then the stricter of the two counts.
#[test]
fn a_device_counts_when_the_log_and_the_row_say_so() {
    let mut bed = Bed::new();
    let carl = |bed: &Bed, device: DeviceId| {
        let mut known = bed.known(CARL);
        known.who.device = Some(device);
        bed.with(known, Right::Read, About::Space(PHOTOS))
    };
    let own = bed.gets_a_phone(CARL, CARL);
    assert!(is_yes(&carl(&bed, own)), "he let it in himself");
    bed.device_is(CARL, own, DeviceState::Pending);
    assert_eq!(carl(&bed, own), May::Behind, "the row is stricter");
    bed.device_is(CARL, own, DeviceState::Revoked);
    assert_eq!(carl(&bed, own), May::Revoked(WhatRevoked::Device));

    let mut bed = Bed::new();
    let from_anna = bed.gets_a_phone(ANNA, CARL);
    assert_eq!(carl(&bed, from_anna), May::Behind, "it waits in the log");

    // a row that nobody signed for
    let unknown = DeviceId::from_bytes([0x99; 16]);
    bed.device_is(CARL, unknown, DeviceState::Active);
    assert_eq!(carl(&bed, unknown), May::Never);
}

/// Carl's laptop asked for a new credential, and the answer was lost on its way. It asked again and got
/// another one. Then somebody comes with the first one.
#[test]
fn a_copy_that_asked_once_has_to_ask_again() {
    let mut bed = Bed::new();
    let lost = CredentialNonce::from_bytes([0x1a; 16]);
    let got = CredentialNonce::from_bytes([0x1b; 16]);
    let laptop = bed.fx.reg.device(&device(CARL)).expect("a good disk");
    bed.fx.reg.seed(&[Change::PutDevice(DeviceRow {
        last_given: Some(LastGiven {
            named: None,
            attempt: 2,
            gave: got,
            restores: RestoreEpoch::ZERO,
            lost: vec![LostCredential {
                credential: lost,
                on: DayStart::of(at(NOW)),
            }],
        }),
        ..laptop.expect("his laptop has a row")
    })]);
    let reads_with = |nonce| {
        let known = Known {
            nonce,
            ..bed.known(CARL)
        };
        bed.with(known, Right::Read, About::Space(PHOTOS))
    };
    assert_eq!(reads_with(lost), May::Expired);
    assert!(is_yes(&reads_with(got)));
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
    assert!(counting.total() <= 14, "{counts:?}");
    assert!(
        !counts.keys().any(|method| method.ends_with("_page")),
        "no list is read: {counts:?}"
    );
}
