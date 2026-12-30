//! Who hears a piece of news, and who does not.

use azlin_regbase::{DeviceId, LogIndex, MemberId, PolicyEpoch, UserGroupId};
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf, Took};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, MemRegistry};
use azlin_seams::{ChainSeq, Stamp};
use azlin_spaces::{Actor, Authority, Judged};
use azlin_wire::refuse::WhatRevoked;
use azlin_wire::values::{Amount, List};
use azlin_wire::verbs::{News, Watch};

use super::*;
use crate::s3d::feed::test_source::{device, may_all};
use crate::s3d::native::test_bed::{Bed, Desk, Fault, ALICE, BOB, HERS, HIS, HOUR};

type Watcher = Allowed<Arc<Desk>, may::Own>;

/// Somebody who watches.
async fn watcher(bed: &Bed, number: u8) -> (Who, Watcher) {
    let (who, guest) = device(bed, ALICE, number).await;
    let ask = Watch {
        cursor: List::new(Vec::new()).unwrap(),
        first: Amount::of(0),
    };
    let allowed = bed.verbs.inner().enter(&guest, &ask).await.unwrap();
    (who, allowed)
}

fn item(whom: Whom, sees: Sees) -> Item {
    Item {
        index: LogIndex::new(1),
        whom,
        sees,
        // which news it is changes no right
        news: News::PolicyChanged {
            epoch: PolicyEpoch::new(1),
        },
    }
}

async fn hears(allowed: &Watcher, whom: Whom, sees: Sees) -> Hears {
    allowed.hears(&item(whom, sees)).await.unwrap()
}

#[tokio::test]
async fn news_of_a_space_is_for_those_who_may_read_there_now() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    for sees in [Sees::Readers(HERS), Sees::Writers(HERS), Sees::Watchers] {
        assert_eq!(hears(&allowed, Whom::Listeners, sees).await, Hears::Yes);
    }
    // she is taken out of this space, and stays in the account
    bed.desk.around().out_of.insert((who.member, HERS));
    for sees in [Sees::Readers(HERS), Sees::Writers(HERS)] {
        assert_eq!(hears(&allowed, Whom::Listeners, sees).await, Hears::No);
    }
    let another = hears(&allowed, Whom::Listeners, Sees::Readers(HIS)).await;
    assert_eq!(another, Hears::Yes);
    let account = hears(&allowed, Whom::Listeners, Sees::Watchers).await;
    assert_eq!(account, Hears::Yes);
}

/// Somebody waits for a key of a space. Whoever cannot give it does not hear that: a guest, who brings no keys for others, and whoever was taken out.
#[tokio::test]
async fn that_somebody_waits_for_a_key_is_for_those_who_may_give_it() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    let (givers, managers) = (Sees::Givers(HERS), Sees::Managers(HERS));
    for sees in [givers, managers] {
        assert_eq!(hears(&allowed, Whom::Listeners, sees).await, Hears::Yes);
    }
    // the space belongs to Bob, and she is a guest there
    bed.desk.around().rights.insert(who.member, may_all(BOB));
    let reads = hears(&allowed, Whom::Listeners, Sees::Readers(HERS)).await;
    assert_eq!(reads, Hears::Yes);
    for sees in [givers, managers] {
        assert_eq!(hears(&allowed, Whom::Listeners, sees).await, Hears::No);
    }
    bed.desk.around().rights.insert(who.member, may_all(ALICE));
    bed.desk.around().out_of.insert((who.member, HERS));
    for sees in [givers, managers] {
        assert_eq!(hears(&allowed, Whom::Listeners, sees).await, Hears::No);
    }
    // a wrap that a whole group opens is replaced only by whoever manages the space
    let of_managers = needs(managers).map(|(_, right, _)| right);
    assert_eq!(of_managers, Some(Right::Manage));
}

/// Somebody waits for the key of a group or of the names. No entry of the team log says that she is one of those who have it, so her device hears
/// nothing. When the log cannot be read, that is an answer of its own.
#[tokio::test]
async fn that_somebody_waits_for_a_key_of_a_group_is_for_the_group() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    let group = UserGroupId::from_bytes([4; 16]);
    for circle in [
        Circle::Group(group),
        Circle::AdminsInGroup(group),
        Circle::Staff,
    ] {
        let whom = Whom::Circle(circle);
        let said = hears(&allowed, whom, Sees::Watchers).await;
        assert_eq!(said, Hears::No, "{circle:?}");
        // that is known only after the log was asked
        assert!(!is_for_others(whom, &who), "{circle:?}");
        bed.desk.around().fault = Some(Fault::NoRows);
        let refused = allowed.hears(&item(whom, Sees::Watchers)).await;
        assert_eq!(refused, Err(Refused::NotReadable), "{circle:?}");
        bed.desk.around().fault = None;
    }
}

/// A right that ended, a credential that ran out and a server that cannot tell are three answers, and none is "no news".
#[tokio::test]
async fn whoever_may_not_watch_any_more_gets_an_answer_and_no_silence() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    let news = item(Whom::Listeners, Sees::Watchers);
    let of_space = item(Whom::Listeners, Sees::Readers(HERS));
    for what in [WhatRevoked::Device, WhatRevoked::Member] {
        let out = May::Revoked(what);
        bed.desk.around().rights.insert(who.member, out);
        for news in [&news, &of_space] {
            let refused = allowed.hears(news).await;
            assert!(matches!(refused, Err(Refused::Revoked(it, _)) if it == what));
        }
        // not even "you may not read there"
        let in_space = allowed.in_space(HERS, Right::Read).await;
        assert!(matches!(in_space, Err(Refused::Revoked(_, _))));
    }
    bed.desk.around().rights.insert(who.member, May::Smaller);
    assert_eq!(allowed.hears(&news).await, Err(Refused::OutOfScope));
    let behind = bed.desk.around().rights.insert(who.member, May::Behind);
    assert_eq!(behind, Some(May::Smaller));
    let refused = allowed.hears(&news).await;
    assert!(matches!(refused, Err(Refused::Behind { .. })));
    let in_space = allowed.in_space(HERS, Right::Read).await;
    assert!(matches!(in_space, Err(Refused::Behind { .. })));

    bed.desk.around().rights.insert(who.member, may_all(ALICE));
    assert_eq!(allowed.hears(&news).await, Ok(Hears::Yes));
    bed.desk.around().now += HOUR;
    assert_eq!(allowed.hears(&news).await, Err(Refused::Expired));
}

#[tokio::test]
async fn news_for_certain_people_goes_to_them_and_to_nobody_else() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    let another = MemberId::from_bytes([9; 16]);
    let (own, its) = (who.member, DeviceId::from_bytes([1; 16]));
    let table = [
        (Audience::AllDevicesOfAccount, Hears::Yes),
        (Audience::MemberDevices(own), Hears::Yes),
        (Audience::MemberDevices(another), Hears::No),
        (Audience::Device(its), Hears::Yes),
        (Audience::Device(DeviceId::from_bytes([2; 16])), Hears::No),
        (Audience::AdminsAndMemberDevices(own), Hears::Yes),
        (Audience::AdminsAndMemberDevices(another), Hears::No),
        (Audience::AccountAdmins, Hears::No),
    ];
    for (audience, expected) in table {
        let whom = Whom::Devices(audience);
        let said = hears(&allowed, whom, Sees::Watchers).await;
        assert_eq!(said, expected, "{audience:?}");
        // what is thrown away unasked is never something that he would have heard
        assert!(
            said == Hears::No || !is_for_others(whom, &who),
            "{audience:?}"
        );
    }
}

/// The role is read when the news goes out. Whoever was an admin in the morning is none after he was made a member.
#[tokio::test]
async fn admins_hear_what_is_for_admins_as_long_as_they_are_some() {
    let bed = Bed::new();
    let (who, allowed) = watcher(&bed, 1).await;
    let another = MemberId::from_bytes([9; 16]);
    let both = [
        Audience::AccountAdmins,
        Audience::AdminsAndMemberDevices(another),
    ];
    let table = [
        (AccountRole::Owner, MemberState::Active, Hears::Yes),
        (AccountRole::Admin, MemberState::Active, Hears::Yes),
        (AccountRole::Admin, MemberState::Suspended, Hears::No),
        (AccountRole::Admin, MemberState::Removed, Hears::No),
        (AccountRole::GroupAdmin, MemberState::Active, Hears::No),
        (AccountRole::Helpdesk, MemberState::Active, Hears::No),
        (AccountRole::Member, MemberState::Active, Hears::No),
        (AccountRole::Guest, MemberState::Active, Hears::No),
    ];
    for (role, state, expected) in table {
        let row = Fixture::personal().member_row(ALICE, who.member, role, state);
        bed.desk.around().registry.seed(&[Change::PutMember(row)]);
        for audience in both {
            let whom = Whom::Devices(audience);
            let said = hears(&allowed, whom, Sees::Watchers).await;
            assert_eq!(said, expected, "{role:?}, {state:?}, {audience:?}");
        }
    }
}

/// A row of a space. A space has one for each person and each key.
fn row(account: AccountId, space: SpaceId, entry: u64) -> Change {
    let judged = Judged {
        by: Actor {
            account,
            member: MemberId::from_bytes([1; 16]),
        },
        authority: Authority::Creator,
        counts_from: Stamp::from_secs(HOUR),
        wait: None,
    };
    let took = Took {
        entry: ChainSeq::new(entry),
        judged,
    };
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Took(space, took),
    })
}

#[tokio::test]
async fn the_list_of_an_account_has_each_of_its_spaces_once() {
    let space = |number: u8| SpaceId::from_bytes([number; 16]);
    let mut registry = MemRegistry::new();
    // the first and the last id that there can be are among them
    for number in [0, 3, 7, 255] {
        for entry in 0..5 {
            registry.seed(&[row(ALICE, space(number), entry)]);
        }
    }
    registry.seed(&[row(BOB, space(5), 0)]);
    let hers = [0, 3, 7, 255].map(space);
    assert_eq!(spaces_of(&registry, &ALICE).unwrap(), hers);
    assert_eq!(spaces_of(&registry, &BOB).unwrap(), [space(5)]);

    let bed = Bed::new();
    let (_, allowed) = watcher(&bed, 1).await;
    bed.desk.around().registry = registry;
    assert_eq!(allowed.spaces_of_account().await.unwrap(), hers);
}

/// A company with 1,000 laptops, each of which watches all day, still has its places for files.
#[tokio::test]
async fn a_watch_takes_no_place_among_the_questions_of_the_account() {
    let bed = Bed::new();
    let (_, allowed) = watcher(&bed, 1).await;
    assert!(allowed.seat.is_some());
    let allowed = allowed.sits_apart();
    assert!(allowed.seat.is_none());
    assert_eq!(allowed.still().await, Ok(()));
}
