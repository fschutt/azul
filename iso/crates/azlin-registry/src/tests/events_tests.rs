//! S9A-14 `audiences` and the apply plumbing (S9A-21: `ApplyCtx` is all an apply may know).

use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, AccountRole, DeviceId, LogIndex, MemberId, MetaGroupId};

use crate::apply::{refusal_defects, settles_to, Applied, ApplyCtx, Refusal, Sure, TimeNotAgreed};
use crate::events::{audience_devices, Audience, AUDIENCE_DEVICES_MAX};
use crate::rows::{DeviceState, MemberState};
use crate::testkit::Fixture;
use crate::{Change, Overlay, RegistryRead, StoreError};

/// The devices of a member in a given state, from the registry.
fn devices_in(f: &Fixture, member: MemberId, state: DeviceState) -> Vec<DeviceId> {
    f.reg
        .devices_of_member(&f.account, &member)
        .unwrap()
        .into_iter()
        .filter(|row| row.state == state)
        .map(|row| row.device)
        .collect()
}

fn sorted(mut ids: Vec<DeviceId>) -> Vec<DeviceId> {
    ids.sort();
    ids.dedup();
    ids
}

/// S9A-14 `audiences`: a business registry with 2 admins of 2 devices each, 3 members of 1 to 3
/// devices, one revoked device, one pending device (and a suspended admin, a helpdesk and a
/// group admin that are none of the admins).
#[test]
fn s9a_14_audiences() {
    let mut f = Fixture::business(2, 3);
    let (account, owner) = (f.account, f.owner);
    let (admin_a, admin_b) = (f.admins[0], f.admins[1]);
    let (member_1, member_2, member_3) = (f.members[0], f.members[1], f.members[2]);
    let revoked = f.add_device(account, admin_a, DeviceState::Revoked);
    let pending = f.pending_device(account, member_2, UnixTime::from_secs(1_800_086_400));
    let suspended = f.add_member(account, AccountRole::Admin, MemberState::Suspended);
    let suspended_device = f.add_device(account, suspended, DeviceState::Active);
    let helpdesk = f.add_member(account, AccountRole::Helpdesk, MemberState::Active);
    let helpdesk_device = f.add_device(account, helpdesk, DeviceState::Active);
    let group_admin = f.add_member(account, AccountRole::GroupAdmin, MemberState::Active);
    let group_admin_device = f.add_device(account, group_admin, DeviceState::Active);
    let lonely = f.add_member(account, AccountRole::Member, MemberState::Active);
    // a device of another account, in the same registry
    let other_account = AccountId::from_bytes([0x0b; 16]);
    let other_member = MemberId::from_bytes([0x0c; 16]);
    let other_device = DeviceId::from_bytes([0x0d; 16]);
    let other_row = f.device_row(
        other_account,
        other_member,
        other_device,
        DeviceState::Active,
    );
    f.reg.seed(&[Change::PutDevice(other_row)]);

    let active = |m| devices_in(&f, m, DeviceState::Active);
    let admins: Vec<DeviceId> = [owner, admin_a, admin_b]
        .into_iter()
        .flat_map(active)
        .collect();
    assert_eq!(
        admins.len(),
        2 + 2 + 2,
        "the owner and both admins have two active devices"
    );
    let admins = sorted(admins);
    let read = |a: &Audience| audience_devices(&f.reg, &account, a).unwrap();

    // AccountAdmins: the ACTIVE devices of the owner and the admins only
    let got = read(&Audience::AccountAdmins);
    assert_eq!(got, admins);
    for excluded in [
        revoked,
        pending,
        suspended_device,
        helpdesk_device,
        group_admin_device,
    ] {
        assert!(!got.contains(&excluded), "{excluded:?} is no admin device");
    }
    // MemberDevices(m): the member's active devices
    assert_eq!(
        read(&Audience::MemberDevices(member_1)),
        sorted(active(member_1))
    );
    assert_eq!(read(&Audience::MemberDevices(member_3)).len(), 3);
    let m2 = read(&Audience::MemberDevices(member_2));
    assert_eq!(m2, sorted(active(member_2)));
    assert!(!m2.contains(&pending), "a pending device receives nothing");
    assert!(
        !read(&Audience::MemberDevices(admin_a)).contains(&revoked),
        "a revoked device receives nothing"
    );
    // AdminsAndMemberDevices(m): the union without duplicates
    let union = read(&Audience::AdminsAndMemberDevices(member_3));
    assert_eq!(union.len(), 6 + 3);
    assert_eq!(
        union,
        sorted(admins.iter().copied().chain(active(member_3)).collect())
    );
    // for an admin the member's devices are already among the admins': no duplicates
    assert_eq!(read(&Audience::AdminsAndMemberDevices(admin_a)), admins);
    // Device(d): whatever its state, a removed device must learn it
    assert_eq!(read(&Audience::Device(revoked)), vec![revoked]);
    assert_eq!(read(&Audience::Device(pending)), vec![pending]);
    assert_eq!(read(&Audience::Device(f.device)), vec![f.device]);
    // a device of another account, or none at all, reaches nobody
    assert!(read(&Audience::Device(other_device)).is_empty());
    assert!(read(&Audience::Device(DeviceId::from_bytes([0xaa; 16]))).is_empty());
    // AllDevicesOfAccount: every active device of the account
    let everything = read(&Audience::AllDevicesOfAccount);
    let mut expected = admins.clone();
    for m in [
        member_1,
        member_2,
        member_3,
        suspended,
        helpdesk,
        group_admin,
    ] {
        expected.extend(active(m));
    }
    assert_eq!(everything, sorted(expected));
    assert!(
        !everything.contains(&revoked)
            && !everything.contains(&pending)
            && !everything.contains(&other_device)
    );
    // a member with no device, and an unknown member
    assert!(read(&Audience::MemberDevices(lonely)).is_empty());
    assert!(read(&Audience::MemberDevices(MemberId::from_bytes([0xbb; 16]))).is_empty());
    // the result is sorted and has no duplicates
    for audience in [
        Audience::AccountAdmins,
        Audience::AllDevicesOfAccount,
        Audience::AdminsAndMemberDevices(member_1),
    ] {
        let ids = read(&audience);
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "{audience:?}");
    }
}

/// The result is bounded: an audience larger than `AUDIENCE_DEVICES_MAX` is an error, never a
/// shorter list.
#[test]
fn s9a_14_an_audience_is_bounded() {
    let mut f = Fixture::personal();
    let (account, owner) = (f.account, f.owner);
    // four members with 1,000 devices each (the owner has one already) and one with 96: exactly 4,096
    let mut admins = vec![owner];
    for _ in 0..4 {
        admins.push(f.add_member(account, AccountRole::Admin, MemberState::Active));
    }
    let mut changes = Vec::new();
    for (index, member) in admins.iter().enumerate() {
        let count = match index {
            0 => 999,
            4 => 96,
            _ => 1_000,
        };
        for _ in 0..count {
            let id = DeviceId::from_bytes(f.rng.bytes::<16>());
            changes.push(Change::PutDevice(f.device_row(
                account,
                *member,
                id,
                DeviceState::Active,
            )));
        }
    }
    f.reg.seed(&changes);
    let all = audience_devices(&f.reg, &account, &Audience::AllDevicesOfAccount).unwrap();
    assert_eq!(all.len(), AUDIENCE_DEVICES_MAX);
    assert_eq!(
        audience_devices(&f.reg, &account, &Audience::AccountAdmins)
            .unwrap()
            .len(),
        AUDIENCE_DEVICES_MAX
    );
    // one device more: the audience is too large, and says so
    let last = admins[4];
    let id = DeviceId::from_bytes(f.rng.bytes::<16>());
    let one_more = f.device_row(account, last, id, DeviceState::Active);
    f.reg.seed(&[Change::PutDevice(one_more)]);
    assert_eq!(
        audience_devices(&f.reg, &account, &Audience::AllDevicesOfAccount),
        Err(StoreError::TooLarge("audience"))
    );
    assert_eq!(
        audience_devices(&f.reg, &account, &Audience::AccountAdmins),
        Err(StoreError::TooLarge("audience"))
    );
    assert_eq!(
        audience_devices(&f.reg, &account, &Audience::MemberDevices(last))
            .unwrap()
            .len(),
        97
    );
}

/// S9A-21 `apply_ctx_is_all_an_apply_may_know`: `ApplyCtx` has exactly `group`, `index`, `now`
/// and `sure` (the struct literal below does not compile with another field, and the source says four).
#[test]
fn s9a_21_apply_ctx_is_all_an_apply_may_know() {
    let ctx = ApplyCtx {
        group: MetaGroupId::FIRST,
        index: LogIndex::new(7),
        now: UnixTime::from_secs(1_800_000_000),
        sure: Sure::Agreed,
    };
    assert_eq!(
        ctx,
        ApplyCtx::new(
            MetaGroupId::FIRST,
            LogIndex::new(7),
            UnixTime::from_secs(1_800_000_000),
            Sure::Agreed
        )
    );
    let ApplyCtx {
        group,
        index,
        now,
        sure,
    } = ctx;
    assert_eq!(
        (group, index.get(), now.as_secs(), sure),
        (MetaGroupId::FIRST, 7, 1_800_000_000, Sure::Agreed)
    );
    // the source: four fields, no clock and no randomness among them
    let source = azlin_proto::pins::gate::code(include_str!("../apply.rs"));
    let body = source
        .split("pub struct ApplyCtx {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    let fields: Vec<&str> = body
        .lines()
        .filter(|l| l.trim_start().starts_with("pub "))
        .collect();
    assert_eq!(fields.len(), 4, "{fields:?}");
    // the fixture builds the context of group 0
    let f = Fixture::new();
    assert_eq!(
        f.ctx(5, 1_800_000_000),
        ApplyCtx::new(
            MetaGroupId::FIRST,
            LogIndex::new(5),
            UnixTime::from_secs(1_800_000_000),
            Sure::Agreed
        )
    );
}

/// The entry with this time, and whether the servers agree on it.
fn at(secs: u64, sure: Sure) -> ApplyCtx {
    let now = UnixTime::from_secs(secs);
    ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(1), now, sure)
}

/// A thief has Anna's paper code. He cuts the servers off from the time servers and sends them a false time.
#[test]
fn an_entry_whose_time_is_not_agreed_begins_and_ends_no_wait() {
    let end = UnixTime::from_secs(1_000);
    for (secs, sure, over) in [
        (999, Sure::Agreed, false),
        (1_000, Sure::Agreed, true),
        (1_000, Sure::NotAgreed, false),
        (9_000_000, Sure::NotAgreed, false),
    ] {
        let ctx = at(secs, sure);
        assert_eq!(ctx.has_ended(end), over, "{secs} {sure:?}");
    }
    assert_eq!(at(1_000, Sure::Agreed).waits_begin(), Ok(()));
    let why = at(1_000, Sure::NotAgreed).waits_begin();
    assert_eq!(why, Err(TimeNotAgreed));
    assert!(refusal_defects(&TimeNotAgreed).is_empty());
    assert!(TimeNotAgreed.spent_nothing(), "the same question again");
}

/// The thief's device counts from second 1,000 on by the clocks, and the servers do not agree on them. Anna stops it at 5,000. Whoever
/// reads the log later sees the stop before the end.
#[test]
fn a_stop_stands_before_the_end_of_what_it_stops() {
    let time = |secs, sure, end: Option<u64>| {
        let end = end.map(UnixTime::from_secs);
        at(secs, sure).time_in_log(end).as_secs()
    };
    assert_eq!(time(5_000, Sure::NotAgreed, Some(1_000)), 999);
    assert_eq!(time(1_000, Sure::NotAgreed, Some(1_000)), 999);
    // no wait is open, or none ends before the entry
    assert_eq!(time(5_000, Sure::NotAgreed, None), 5_000);
    assert_eq!(time(999, Sure::NotAgreed, Some(1_000)), 999);
    // the servers agree: the wait is over, and the entry comes after it
    assert_eq!(time(5_000, Sure::Agreed, Some(1_000)), 5_000);
}

/// The clock of one server runs a day ahead. Nobody becomes an admin early there.
#[test]
fn waits_go_by_the_time_of_the_group_and_not_by_one_clock() {
    let mut f = Fixture::new();
    let secs = UnixTime::from_secs;
    assert_eq!(settles_to(&f.reg, secs(500)), Ok(secs(500)));
    f.reg.agree_until(secs(1_000));
    assert_eq!(settles_to(&f.reg, secs(999)), Ok(secs(999)));
    assert_eq!(settles_to(&f.reg, secs(87_400)), Ok(secs(1_000)));
    // the same for whoever asks in the middle of an entry
    let over = Overlay::new(&f.reg);
    assert_eq!(settles_to(&over, secs(87_400)), Ok(secs(1_000)));
}

#[test]
fn s9a_applied_carries_changes_events_effects_and_a_reply() {
    let applied = Applied::nothing("refused");
    assert!(applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty());
    assert_eq!(applied.reply, "refused");
    let mapped = applied.map(|reply| reply.len());
    assert_eq!(mapped.reply, 7);
    let mut f = Fixture::personal();
    let mut changed = f.reg.account(&f.account).unwrap().unwrap();
    changed.seats = 9;
    let applied = Applied {
        changes: vec![Change::PutAccount(changed)],
        events: Vec::new(),
        effects: vec![crate::Effect::RevokeLinksOfMember {
            account: f.account,
            member: f.owner,
        }],
        reply: (),
    };
    assert_eq!(f.commit(&applied).unwrap(), Vec::new());
    assert_eq!(f.reg.account(&f.account).unwrap().unwrap().seats, 9);
}
