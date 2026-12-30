//! S9A-04 to S9A-07: the store seam. A failed read is an error; an overlay answers its own writes and
//! leaves its base alone; a commit applies in order, all or none; pages are bounded and stable.

use azlin_content::PackId;
use azlin_keys::UnixTime;
use azlin_regbase::{
    AccountId, AccountRole, AnchorSet, DayStart, DeviceId, FamilyId, KeyEpoch, KeyWindow,
    LeaderTime, MemberId, MetaGroupId, ObjectName, SpaceId, TokenHash, UserGroupId, VoterId,
};
use azlin_seams::Hash48;

use crate::digest::registry_digest;
use crate::entries::{EntriesLimit, EntryKey, LogOf};
use crate::error::ApplyError;
use crate::events::{audience_devices, Audience};
use crate::family::{classify, rotate};
use crate::rows::{
    DeviceState, FamilyRow, KeyEpochRow, KeyKind, KeyState, LogAction, LogLine, MemberState,
    RevocationRow, RevocationSubject, RevokeReason, VoterSet,
};
use crate::space_rows::SpaceRowKey;
use crate::store::{
    GroupMemberKey, KeyEpochKey, LogSeq, Overlay, RegistryStore, LOG_LINES_KEPT, PAGE_MAX,
};
use crate::sync_rows::{ObjectAt, SyncRowKey};
use crate::team_rows::TeamRowKey;
use crate::testkit::{filler_signer, from_map, CountingRead, FaultyRead, Fixture, SeededRng};
use crate::{Change, MemRegistry, PageLimit, RegistryRead, StoreError};

fn day(n: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(1_800_000_000 + n * 86_400))
}

fn at(secs: u64) -> LeaderTime {
    UnixTime::from_secs(secs)
}

/// The ids a test reads with.
struct Keys {
    account: AccountId,
    member: MemberId,
    device: DeviceId,
    family: FamilyId,
    subject: RevocationSubject,
    object: ObjectAt,
}

/// A registry with a bit of everything and the keys to read it with.
fn registry() -> (MemRegistry, Keys) {
    let mut fixture = Fixture::business(2, 4);
    let (account, owner, device) = (fixture.account, fixture.owner, fixture.device);
    let (family, _) = fixture.add_family(device).unwrap();
    fixture.reg.seed(&[
        Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::Family(family),
            at: day(1),
            reason: RevokeReason::Reuse,
            prune_after: Some(day(2)),
        }),
        Change::AppendLog(LogLine {
            account,
            at: day(1),
            action: LogAction::TokenReuse,
            by: None,
            detail: azlin_regbase::SmallText::empty(),
        }),
        Change::PutVoters(VoterSet::new(vec![VoterId::new(1), VoterId::new(2)]).unwrap()),
    ]);
    let keys = Keys {
        account,
        member: owner,
        device,
        family,
        subject: RevocationSubject::Family(family),
        object: ObjectAt {
            account,
            space: SpaceId::from_bytes([1; 16]),
            name: ObjectName::Pack {
                id: PackId::from_bytes([1; 16]),
            },
        },
    };
    (fixture.reg, keys)
}

/// Every method of the trait once, in this order, as a unit result (47 methods: 23 before the user groups, 7 for them, 5 for the signed logs, 5 for spaces and teams, 4 for the files, 3 for the invitations).
fn call_each(view: &impl RegistryRead, k: &Keys) -> Vec<(&'static str, Result<(), StoreError>)> {
    let limit = PageLimit::MAX;
    let group = UserGroupId::from_bytes([1; 16]);
    vec![
        ("account", view.account(&k.account).map(drop)),
        ("member", view.member(&k.account, &k.member).map(drop)),
        ("device", view.device(&k.device).map(drop)),
        ("family", view.family(&k.family).map(drop)),
        ("revocation", view.revocation(&k.subject).map(drop)),
        (
            "devices_of_member",
            view.devices_of_member(&k.account, &k.member).map(drop),
        ),
        (
            "families_of_device",
            view.families_of_device(&k.device).map(drop),
        ),
        (
            "members_page",
            view.members_page(&k.account, None, limit).map(drop),
        ),
        (
            "devices_page",
            view.devices_page(&k.account, None, limit).map(drop),
        ),
        (
            "families_page",
            view.families_page(&k.account, None, limit).map(drop),
        ),
        ("accounts_page", view.accounts_page(None, limit).map(drop)),
        ("log_page", view.log_page(&k.account, None, limit).map(drop)),
        (
            "revocations_page",
            view.revocations_page(None, limit).map(drop),
        ),
        ("stored", view.stored(&k.account).map(drop)),
        ("anchors", view.anchors().map(drop)),
        ("voters", view.voters().map(drop)),
        ("key_epochs", view.key_epochs(MetaGroupId::FIRST).map(drop)),
        (
            "key_epochs_page",
            view.key_epochs_page(None, limit).map(drop),
        ),
        (
            "devices_hold_due",
            view.devices_hold_due(at(1_900_000_000), limit).map(drop),
        ),
        (
            "devices_unapproved_before",
            view.devices_unapproved_before(day(5), limit).map(drop),
        ),
        (
            "accounts_step_due",
            view.accounts_step_due(at(1_900_000_000), limit).map(drop),
        ),
        (
            "families_idle_before",
            view.families_idle_before(day(5), limit).map(drop),
        ),
        (
            "revocations_prunable",
            view.revocations_prunable(day(5), limit).map(drop),
        ),
        ("group", view.group(&k.account, &group).map(drop)),
        (
            "groups_page",
            view.groups_page(&k.account, None, limit).map(drop),
        ),
        (
            "group_member",
            view.group_member(&k.account, &group, &k.member).map(drop),
        ),
        (
            "groups_of_member",
            view.groups_of_member(&k.account, &k.member).map(drop),
        ),
        (
            "group_members_page",
            view.group_members_page(&k.account, None::<&GroupMemberKey>, limit)
                .map(drop),
        ),
        (
            "group_policy",
            view.group_policy(&k.account, &group).map(drop),
        ),
        (
            "group_policies_page",
            view.group_policies_page(&k.account, None, limit).map(drop),
        ),
        (
            "log_entry",
            view.log_entry(&k.account, &EntryKey::first_of(LogOf::Team))
                .map(drop),
        ),
        ("log_end", view.log_end(&k.account, &LogOf::Team).map(drop)),
        (
            "entries_page",
            view.entries_page(
                &k.account,
                &EntryKey::first_of(LogOf::Team),
                EntriesLimit::MAX,
            )
            .map(drop),
        ),
        (
            "log_mark",
            view.log_mark(&k.account, &LogOf::Team).map(drop),
        ),
        (
            "logs_due",
            view.logs_due(at(1_900_000_000), limit).map(drop),
        ),
        (
            "space_row",
            view.space_row(&k.account, &SpaceRowKey::Root).map(drop),
        ),
        (
            "space_rows_page",
            view.space_rows_page(&k.account, &SpaceRowKey::Root, EntriesLimit::MAX)
                .map(drop),
        ),
        (
            "space_owner",
            view.space_owner(&SpaceId::from_bytes([7; 16])).map(drop),
        ),
        (
            "team_row",
            view.team_row(&k.account, &TeamRowKey::Note(k.device))
                .map(drop),
        ),
        (
            "team_rows_page",
            view.team_rows_page(&k.account, &TeamRowKey::FIRST, EntriesLimit::MAX)
                .map(drop),
        ),
        (
            "sync_row",
            view.sync_row(&k.account, &SyncRowKey::Account).map(drop),
        ),
        (
            "sync_rows_page",
            view.sync_rows_page(&k.account, &SyncRowKey::Account, limit)
                .map(drop),
        ),
        (
            "sync_due",
            view.sync_due(at(1_900_000_000), limit).map(drop),
        ),
        ("object", view.object(&k.object).map(drop)),
        (
            "invitation",
            view.invitation(&Hash48::from_bytes([1; 48])).map(drop),
        ),
        (
            "invitations_page",
            view.invitations_page(None, limit).map(drop),
        ),
        (
            "invitations_over",
            view.invitations_over(day(5), limit).map(drop),
        ),
    ]
}

/// S9A-04 `a_failed_read_is_an_error_not_absent` [M]: `FaultyRead` fails the n-th read; for every
/// method of the trait in turn that read answers `Err`, and the others answer; every method is
/// among the ones counted (a method added to the trait without a wrapper fails here).
#[test]
fn s9a_04_a_failed_read_is_an_error_not_absent() {
    let (reg, keys) = registry();
    let counting = CountingRead::new(&reg);
    let names: Vec<&str> = call_each(&counting, &keys)
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(names.len(), 47);
    let counted = counting.counts();
    assert_eq!(
        counted.len(),
        47,
        "every method of the trait is a distinct counted read"
    );
    for name in &names {
        assert_eq!(counted.get(*name), Some(&1), "{name}");
    }
    for fail_at in 1..=47 {
        let faulty = FaultyRead::new(&reg, fail_at);
        for (index, (name, result)) in call_each(&faulty, &keys).into_iter().enumerate() {
            if index + 1 == fail_at {
                assert_eq!(
                    result,
                    Err(StoreError::Unavailable),
                    "{name} (read {fail_at})"
                );
            } else {
                assert_eq!(result, Ok(()), "{name} (read {fail_at})");
            }
        }
        assert_eq!(faulty.calls(), 47);
    }
}

/// A transition built on the family rules (a refresh): a failed read is an error and never the
/// absence of the family.
fn sample_refresh(
    view: &impl RegistryRead,
    family: &FamilyId,
    presented: &TokenHash,
    new: TokenHash,
) -> Result<Option<FamilyRow>, ApplyError> {
    let Some(row) = view.family(family)? else {
        return Ok(None);
    };
    let m = classify(&row, presented);
    match rotate(&row, m, new, day(3)) {
        Ok(rotated) => Ok(Some(rotated)),
        Err(_) => Ok(Some(row)),
    }
}

#[test]
fn s9a_04_sample_transitions_return_the_error_of_a_failed_read() {
    let mut fixture = Fixture::personal();
    let (family, token) = (fixture.family, fixture.token.hash);
    // the transition works on a healthy view, and reports the family as absent only when it is
    let healthy = sample_refresh(
        &fixture.reg,
        &family,
        &token,
        TokenHash::from_bytes([9; 32]),
    );
    assert_eq!(healthy.unwrap().unwrap().generation.get(), 1);
    assert_eq!(
        sample_refresh(&fixture.reg, &FamilyId::from_bytes([1; 16]), &token, token),
        Ok(None)
    );
    let faulty = FaultyRead::new(&fixture.reg, 1);
    assert_eq!(
        sample_refresh(&faulty, &family, &token, token),
        Err(ApplyError::Store(StoreError::Unavailable)),
        "a failed read is not an absent family"
    );

    // audience_devices: every one of its reads, in every audience, fails as an error
    let (account, owner) = (fixture.account, fixture.owner);
    let device = fixture.add_device(account, owner, DeviceState::Active);
    let member = fixture.add_member(account, AccountRole::Admin, MemberState::Active);
    fixture.add_device(account, member, DeviceState::Active);
    for audience in [
        Audience::AccountAdmins,
        Audience::MemberDevices(owner),
        Audience::Device(device),
        Audience::AdminsAndMemberDevices(member),
        Audience::AllDevicesOfAccount,
    ] {
        let counting = CountingRead::new(&fixture.reg);
        assert!(audience_devices(&counting, &account, &audience).is_ok());
        let reads = counting.total();
        assert!(reads >= 1, "{audience:?}");
        for fail_at in 1..=reads {
            let faulty = FaultyRead::new(&fixture.reg, fail_at);
            assert_eq!(
                audience_devices(&faulty, &account, &audience),
                Err(StoreError::Unavailable),
                "{audience:?}, read {fail_at} of {reads}"
            );
        }
    }
}

/// The same answers from two views of every read the trait has, with several limits and cursors.
fn assert_same_views(label: &str, a: &impl RegistryRead, b: &impl RegistryRead) {
    let accounts = b.accounts_page(None, PageLimit::MAX).unwrap();
    for limit in [1usize, 2, 3, 1000] {
        let l = PageLimit::new(limit).unwrap();
        assert_eq!(
            a.accounts_page(None, l),
            b.accounts_page(None, l),
            "{label}: accounts {limit}"
        );
        for row in &accounts {
            assert_eq!(
                a.accounts_page(Some(&row.account), l),
                b.accounts_page(Some(&row.account), l),
                "{label}: accounts after, {limit}"
            );
        }
    }
    for account in accounts
        .iter()
        .map(|row| row.account)
        .chain([AccountId::from_bytes([0xdd; 16])])
    {
        assert_eq!(a.account(&account), b.account(&account), "{label}: account");
        for limit in [1usize, 2, 3, 1000] {
            let l = PageLimit::new(limit).unwrap();
            assert_eq!(
                a.members_page(&account, None, l),
                b.members_page(&account, None, l),
                "{label}: members"
            );
            assert_eq!(
                a.devices_page(&account, None, l),
                b.devices_page(&account, None, l),
                "{label}: devices"
            );
            assert_eq!(
                a.families_page(&account, None, l),
                b.families_page(&account, None, l),
                "{label}: families"
            );
            assert_eq!(
                a.log_page(&account, None, l),
                b.log_page(&account, None, l),
                "{label}: log"
            );
            for member in b.members_page(&account, None, PageLimit::MAX).unwrap() {
                assert_eq!(
                    a.members_page(&account, Some(&member.member), l),
                    b.members_page(&account, Some(&member.member), l),
                    "{label}: members after"
                );
                assert_eq!(
                    a.member(&account, &member.member),
                    b.member(&account, &member.member)
                );
                assert_eq!(
                    a.devices_of_member(&account, &member.member),
                    b.devices_of_member(&account, &member.member),
                    "{label}: devices of member"
                );
            }
            for device in b.devices_page(&account, None, PageLimit::MAX).unwrap() {
                assert_eq!(
                    a.devices_page(&account, Some(&device.device), l),
                    b.devices_page(&account, Some(&device.device), l),
                    "{label}: devices after"
                );
                assert_eq!(a.device(&device.device), b.device(&device.device));
                assert_eq!(
                    a.families_of_device(&device.device),
                    b.families_of_device(&device.device),
                    "{label}: families of device"
                );
            }
            for family in b.families_page(&account, None, PageLimit::MAX).unwrap() {
                assert_eq!(
                    a.families_page(&account, Some(&family.family), l),
                    b.families_page(&account, Some(&family.family), l),
                    "{label}: families after"
                );
                assert_eq!(a.family(&family.family), b.family(&family.family));
            }
            for line in b.log_page(&account, None, PageLimit::MAX).unwrap() {
                assert_eq!(
                    a.log_page(&account, Some(line.seq), l),
                    b.log_page(&account, Some(line.seq), l),
                    "{label}: log after"
                );
            }
        }
    }
    for limit in [1usize, 2, 5, 1000] {
        let l = PageLimit::new(limit).unwrap();
        assert_eq!(
            a.revocations_page(None, l),
            b.revocations_page(None, l),
            "{label}: revocations"
        );
        for row in b.revocations_page(None, PageLimit::MAX).unwrap() {
            assert_eq!(
                a.revocations_page(Some(&row.subject), l),
                b.revocations_page(Some(&row.subject), l),
                "{label}: revocations after"
            );
            assert_eq!(a.revocation(&row.subject), b.revocation(&row.subject));
        }
        assert_eq!(
            a.key_epochs_page(None, l),
            b.key_epochs_page(None, l),
            "{label}: key epochs"
        );
        for row in b.key_epochs_page(None, PageLimit::MAX).unwrap() {
            let key = KeyEpochKey::of(&row);
            assert_eq!(
                a.key_epochs_page(Some(&key), l),
                b.key_epochs_page(Some(&key), l)
            );
        }
        for now in [at(1_700_000_000), at(1_800_050_000), at(1_900_000_000)] {
            assert_eq!(
                a.devices_hold_due(now, l),
                b.devices_hold_due(now, l),
                "{label}: hold due"
            );
            assert_eq!(
                a.accounts_step_due(now, l),
                b.accounts_step_due(now, l),
                "{label}: step due"
            );
        }
        for d in [day(0), day(3), day(50)] {
            assert_eq!(
                a.families_idle_before(d, l),
                b.families_idle_before(d, l),
                "{label}: idle"
            );
            assert_eq!(
                a.revocations_prunable(d, l),
                b.revocations_prunable(d, l),
                "{label}: prunable"
            );
            assert_eq!(
                a.devices_unapproved_before(d, l),
                b.devices_unapproved_before(d, l),
                "{label}: unapproved"
            );
        }
    }
    assert_eq!(a.anchors(), b.anchors(), "{label}: anchors");
    assert_eq!(a.voters(), b.voters(), "{label}: voters");
    for group in [MetaGroupId::FIRST, MetaGroupId::new(1)] {
        assert_eq!(
            a.key_epochs(group),
            b.key_epochs(group),
            "{label}: key epochs of group"
        );
    }
}

/// A registry with devices in holds, families of different days, revocations that can be pruned,
/// log lines, an account with a step due, anchors, voters and key epochs.
fn busy_registry() -> (MemRegistry, Vec<AccountId>) {
    let mut fixture = Fixture::business(2, 4);
    let (account, owner) = (fixture.account, fixture.owner);
    let mut changes = Vec::new();
    for n in 0..6u64 {
        let device = fixture.pending_device(account, owner, at(1_800_000_000 + 1_000 * n));
        let (family, _) = fixture.add_family(device).unwrap();
        let mut row = fixture.reg.family(&family).unwrap().unwrap();
        row.last_used = day(n);
        changes.push(Change::PutFamily(row));
        changes.push(Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::Device(device),
            at: day(n),
            reason: RevokeReason::DeviceRemoved,
            prune_after: if n % 2 == 0 { Some(day(n + 1)) } else { None },
        }));
    }
    for n in 0..5u64 {
        changes.push(Change::AppendLog(LogLine {
            account,
            at: day(n),
            action: LogAction::Lockdown,
            by: None,
            detail: azlin_regbase::SmallText::new("lockdown").unwrap(),
        }));
    }
    let mut a = fixture.reg.account(&account).unwrap().unwrap();
    a.step_due = Some(day(2));
    changes.push(Change::PutAccount(a));
    changes.push(Change::PutAnchors(AnchorSet {
        payments: vec![KeyWindow {
            public: filler_signer(1),
            not_before: at(0),
            not_after: None,
            revoked_from: None,
        }],
        from: from_map(5),
        ..AnchorSet::empty()
    }));
    changes.push(Change::PutVoters(
        VoterSet::new(vec![VoterId::new(7)]).unwrap(),
    ));
    for epoch in 1..=3u32 {
        changes.push(Change::PutKeyEpoch(key_row(
            MetaGroupId::FIRST,
            KeyKind::Credential,
            epoch,
        )));
    }
    fixture.reg.seed(&changes);
    // a second and a third account, with one device each
    let mut accounts = vec![account];
    for kind in [
        crate::base::AccountKind::Personal,
        crate::base::AccountKind::Family,
    ] {
        let id = AccountId::from_bytes(fixture.rng.bytes::<16>());
        let row = fixture.account_row(id, kind);
        let member = MemberId::from_bytes(fixture.rng.bytes::<16>());
        let member_row = fixture.member_row(id, member, AccountRole::Owner, MemberState::Active);
        fixture
            .reg
            .seed(&[Change::PutAccount(row), Change::PutMember(member_row)]);
        fixture.add_device(id, member, DeviceState::Active);
        accounts.push(id);
    }
    (fixture.reg, accounts)
}

fn key_row(group: MetaGroupId, kind: KeyKind, epoch: u32) -> KeyEpochRow {
    KeyEpochRow {
        group,
        kind,
        epoch: KeyEpoch::new(epoch),
        public: filler_signer(epoch as u8),
        cert: None,
        not_before: at(1_000 * u64::from(epoch)),
        not_after: at(1_000 * u64::from(epoch) + 500),
        state: KeyState::Active,
        failure: None,
        sealed: Vec::new(),
    }
}

/// S9A-05 `overlay_sees_its_writes_and_leaves_the_base_alone`: after `push`, every read answers the
/// overlay's rows exactly as a store that committed the same changes does (a row put, a row deleted,
/// a row put twice: the last wins); the base is unchanged until `commit(into_changes())` and dropping
/// the overlay discards everything.
#[test]
fn s9a_05_overlay_sees_its_writes_and_leaves_the_base_alone() {
    let (base, accounts) = busy_registry();
    let account = accounts[0];
    let before = registry_digest(&base).unwrap();
    let mut rng = SeededRng::new(5);

    // changes of every kind, with rows written twice and written then deleted
    let some_member = base
        .members_page(&account, None, PageLimit::MAX)
        .unwrap()
        .remove(1);
    let devices = base.devices_page(&account, None, PageLimit::MAX).unwrap();
    let due = devices
        .iter()
        .find(|d| d.state == DeviceState::Pending)
        .unwrap()
        .clone();
    let families = base.families_page(&account, None, PageLimit::MAX).unwrap();
    let prunable = base
        .revocations_page(None, PageLimit::MAX)
        .unwrap()
        .remove(0);
    let mut changes: Vec<Change> = Vec::new();
    // a pending device whose hold is over becomes active: it leaves the work list
    let mut activated = due.clone();
    activated.state = DeviceState::Active;
    changes.push(Change::PutDevice(activated));
    // a new pending device that is due at once
    let mut fixture = Fixture::new();
    fixture.rng = SeededRng::new(0xfeed);
    let fresh = fixture.pending_device(account, some_member.member, at(1_800_000_001));
    let mut fresh_row = fixture.reg.device(&fresh).unwrap().unwrap();
    changes.push(Change::PutDevice(fresh_row.clone()));
    fresh_row.last_seen = day(9);
    changes.push(Change::PutDevice(fresh_row));
    // a family deleted, one rewritten, one new, one written and deleted and written again
    changes.push(Change::DeleteFamily(families[0].family));
    let mut rewritten = families[1].clone();
    rewritten.last_used = day(40);
    changes.push(Change::PutFamily(rewritten));
    let mut new_family = families[2].clone();
    new_family.family = FamilyId::from_bytes([0x5a; 16]);
    new_family.last_used = day(0);
    changes.push(Change::PutFamily(new_family.clone()));
    changes.push(Change::DeleteFamily(new_family.family));
    changes.push(Change::PutFamily(new_family));
    // revocations: one pruned away, one new and prunable
    changes.push(Change::DeleteRevocation(prunable.subject));
    changes.push(Change::PutRevocation(RevocationRow {
        subject: RevocationSubject::Member(account, some_member.member),
        at: day(3),
        reason: RevokeReason::MemberRemoved,
        prune_after: Some(day(1)),
    }));
    // an account whose step is no longer due, a new account, a member whose role changed
    let mut account_row = base.account(&account).unwrap().unwrap();
    account_row.step_due = None;
    changes.push(Change::PutAccount(account_row.clone()));
    let new_account = AccountId::from_bytes([0x01; 16]);
    let mut other = account_row.clone();
    other.account = new_account;
    other.step_due = Some(day(0));
    changes.push(Change::PutAccount(other));
    let mut member = some_member.clone();
    member.role = AccountRole::Guest;
    changes.push(Change::PutMember(member));
    // log lines on an account that has some and on one that has none
    for n in 0..3 {
        changes.push(Change::AppendLog(LogLine {
            account,
            at: day(10 + n),
            action: LogAction::Ban,
            by: None,
            detail: azlin_regbase::SmallText::empty(),
        }));
    }
    changes.push(Change::AppendLog(LogLine {
        account: new_account,
        at: day(1),
        action: LogAction::Locked,
        by: None,
        detail: azlin_regbase::SmallText::empty(),
    }));
    // anchors and voters replaced, key epochs added and rewritten
    changes.push(Change::PutAnchors(AnchorSet::empty()));
    changes.push(Change::PutVoters(VoterSet::empty()));
    changes.push(Change::PutKeyEpoch(key_row(
        MetaGroupId::FIRST,
        KeyKind::Credential,
        2,
    )));
    let mut rewritten_key = key_row(MetaGroupId::FIRST, KeyKind::Credential, 3);
    rewritten_key.state = KeyState::Retired;
    changes.push(Change::PutKeyEpoch(rewritten_key));
    changes.push(Change::PutKeyEpoch(key_row(
        MetaGroupId::new(1),
        KeyKind::Identity,
        1,
    )));
    // one key row of the base removed, one written and removed again, one that was never there
    let mut written = key_row(MetaGroupId::FIRST, KeyKind::Identity, 4);
    changes.push(Change::PutKeyEpoch(written.clone()));
    changes.push(Change::DeleteKeyEpoch(KeyEpochKey::of(&written)));
    changes.push(Change::DeleteKeyEpoch(KeyEpochKey::of(&key_row(
        MetaGroupId::FIRST,
        KeyKind::Credential,
        1,
    ))));
    written.epoch = KeyEpoch::new(9);
    changes.push(Change::DeleteKeyEpoch(KeyEpochKey::of(&written)));
    // the order of the changes is part of the test: shuffle the independent halves, not the lot
    let tail = changes.split_off(changes.len() / 2);
    let mut halves = [changes, tail];
    rng.shuffle(&mut halves);
    let changes: Vec<Change> = halves.into_iter().flatten().collect();

    let mut committed = base.clone();
    committed.commit(&changes).unwrap();
    let numbers: Vec<KeyEpoch> = committed
        .key_epochs(MetaGroupId::FIRST)
        .unwrap()
        .iter()
        .map(|row| row.epoch)
        .collect();
    assert_eq!(
        numbers,
        [KeyEpoch::new(2), KeyEpoch::new(3)],
        "the removed key rows are gone"
    );
    let mut overlay = Overlay::new(&base);
    assert_same_views("empty overlay", &overlay, &base);
    overlay.push(&changes);
    assert_eq!(overlay.changes(), changes.as_slice());
    assert_same_views("overlay", &overlay, &committed);

    // the base was not written
    assert_eq!(registry_digest(&base).unwrap(), before);
    assert_ne!(registry_digest(&committed).unwrap(), before);
    // committing what the overlay holds gives the committed registry
    let pushed = overlay.into_changes();
    let mut again = base.clone();
    again.commit(&pushed).unwrap();
    assert_eq!(
        registry_digest(&again).unwrap(),
        registry_digest(&committed).unwrap()
    );
    // a dropped overlay discards everything
    let fresh_overlay = Overlay::new(&base);
    assert_same_views("fresh overlay", &fresh_overlay, &base);
    // pushing in two calls is pushing in one
    let (first, second) = changes.split_at(changes.len() / 3);
    let mut two = Overlay::new(&base);
    two.push(first);
    two.push(second);
    assert_same_views("two pushes", &two, &committed);
    // an overlay over an overlay
    let mut inner = Overlay::new(&base);
    inner.push(first);
    let mut outer = Overlay::new(&inner);
    outer.push(second);
    assert_same_views("overlay of an overlay", &outer, &committed);
}

#[test]
fn s9a_05_an_overlay_fails_when_its_base_fails() {
    let (base, keys) = registry();
    let faulty = FaultyRead::new(&base, 1);
    let overlay = Overlay::new(&faulty);
    assert_eq!(overlay.account(&keys.account), Err(StoreError::Unavailable));
    // a row the overlay holds is answered without asking the base
    let faulty_base = FaultyRead::new(&base, 1);
    let mut over_faulty = Overlay::new(&faulty_base);
    let row = base.account(&keys.account).unwrap().unwrap();
    over_faulty.push(&[Change::PutAccount(row.clone())]);
    assert_eq!(over_faulty.account(&keys.account), Ok(Some(row)));
    assert_eq!(faulty_base.calls(), 0);
}

#[test]
fn s9a_05_the_overlay_log_keeps_the_newest_lines_like_a_commit() {
    let mut fixture = Fixture::personal();
    let account = fixture.account;
    let lines: Vec<Change> = (0..LOG_LINES_KEPT - 2)
        .map(|n| {
            Change::AppendLog(LogLine {
                account,
                at: day(n as u64),
                action: LogAction::TokenReuse,
                by: None,
                detail: azlin_regbase::SmallText::empty(),
            })
        })
        .collect();
    fixture.reg.commit(&lines).unwrap();
    let more: Vec<Change> = (0..5)
        .map(|n| {
            Change::AppendLog(LogLine {
                account,
                at: day(500 + n),
                action: LogAction::Ban,
                by: None,
                detail: azlin_regbase::SmallText::empty(),
            })
        })
        .collect();
    let mut committed = fixture.reg.clone();
    committed.commit(&more).unwrap();
    let mut overlay = Overlay::new(&fixture.reg);
    overlay.push(&more);
    assert_same_views("log overlay", &overlay, &committed);
    assert_eq!(
        overlay
            .log_page(&account, None, PageLimit::MAX)
            .unwrap()
            .len(),
        LOG_LINES_KEPT
    );
}

/// S9A-06 `changes_commit_in_order`: a change list is applied in order (put then delete, delete then
/// put, put twice); an `AppendLog` beyond `LOG_LINES_KEPT` drops the oldest line of that account
/// only; a commit that cannot be made writes nothing.
#[test]
fn s9a_06_changes_commit_in_order() {
    let mut fixture = Fixture::personal();
    let (account, device, family) = (fixture.account, fixture.device, fixture.family);
    let row = fixture.reg.family(&family).unwrap().unwrap();
    let mut changed = row.clone();
    changed.last_used = day(7);
    // put, delete, put again: present with the last value
    fixture
        .reg
        .commit(&[
            Change::DeleteFamily(family),
            Change::PutFamily(row.clone()),
            Change::PutFamily(changed.clone()),
        ])
        .unwrap();
    assert_eq!(fixture.reg.family(&family).unwrap(), Some(changed.clone()));
    // put, then delete: gone, and its place in every index
    fixture
        .reg
        .commit(&[Change::PutFamily(row.clone()), Change::DeleteFamily(family)])
        .unwrap();
    assert_eq!(fixture.reg.family(&family).unwrap(), None);
    assert!(fixture.reg.families_of_device(&device).unwrap().is_empty());
    assert!(fixture
        .reg
        .families_page(&account, None, PageLimit::MAX)
        .unwrap()
        .is_empty());
    // a family that moves to another device leaves the first device's list
    let other_device = fixture.add_device(account, fixture.owner, DeviceState::Active);
    fixture
        .reg
        .commit(&[Change::PutFamily(row.clone())])
        .unwrap();
    let mut moved = row.clone();
    moved.device = other_device;
    fixture
        .reg
        .commit(&[Change::PutFamily(moved.clone())])
        .unwrap();
    assert!(fixture.reg.families_of_device(&device).unwrap().is_empty());
    assert_eq!(
        fixture.reg.families_of_device(&other_device).unwrap(),
        vec![moved]
    );
    // deleting what is not there changes nothing
    fixture
        .reg
        .commit(&[
            Change::DeleteFamily(FamilyId::from_bytes([9; 16])),
            Change::DeleteRevocation(RevocationSubject::Family(FamilyId::from_bytes([9; 16]))),
        ])
        .unwrap();
    fixture.reg.commit(&[]).unwrap();

    // the log: positions grow, and beyond the bound the oldest line of THAT account is dropped
    let other = AccountId::from_bytes([0x0b; 16]);
    let line = |account: AccountId, n: u64| LogLine {
        account,
        at: day(n),
        action: LogAction::Ban,
        by: None,
        detail: azlin_regbase::SmallText::empty(),
    };
    let mut changes = Vec::new();
    for n in 0..LOG_LINES_KEPT as u64 {
        changes.push(Change::AppendLog(line(account, n)));
    }
    changes.push(Change::AppendLog(line(other, 0)));
    changes.push(Change::AppendLog(line(other, 1)));
    fixture.reg.commit(&changes).unwrap();
    let log = fixture
        .reg
        .log_page(&account, None, PageLimit::MAX)
        .unwrap();
    assert_eq!(log.len(), LOG_LINES_KEPT);
    assert_eq!(log[0].seq, LogSeq::new(0));
    fixture
        .reg
        .commit(&[
            Change::AppendLog(line(account, 1000)),
            Change::AppendLog(line(account, 1001)),
        ])
        .unwrap();
    let log = fixture
        .reg
        .log_page(&account, None, PageLimit::MAX)
        .unwrap();
    assert_eq!(log.len(), LOG_LINES_KEPT, "the bound holds");
    assert_eq!(
        log[0].seq,
        LogSeq::new(2),
        "the two oldest lines were dropped"
    );
    assert_eq!(log[0].line.at, day(2));
    assert_eq!(
        log.last().unwrap().seq,
        LogSeq::new(LOG_LINES_KEPT as u64 + 1)
    );
    assert_eq!(log.last().unwrap().line.at, day(1001));
    // positions only grow, the lines of another account are untouched
    let other_log = fixture.reg.log_page(&other, None, PageLimit::MAX).unwrap();
    assert_eq!(
        other_log.iter().map(|l| l.seq.get()).collect::<Vec<_>>(),
        [0, 1]
    );
    // paging by position
    let after = fixture
        .reg
        .log_page(
            &account,
            Some(LogSeq::new(150)),
            PageLimit::new(10).unwrap(),
        )
        .unwrap();
    assert_eq!(
        after.iter().map(|l| l.seq.get()).collect::<Vec<_>>(),
        (151..161).collect::<Vec<u64>>()
    );
}

#[test]
fn s9a_06_a_commit_that_cannot_be_made_writes_nothing() {
    let mut fixture = Fixture::personal();
    let before = registry_digest(&fixture.reg).unwrap();
    let too_many = AnchorSet {
        payments: vec![
            KeyWindow {
                public: filler_signer(1),
                not_before: at(0),
                not_after: None,
                revoked_from: None
            };
            crate::base::ANCHOR_WINDOWS_MAX + 1
        ],
        ..AnchorSet::empty()
    };
    let (account, owner) = (fixture.account, fixture.owner);
    let device = DeviceId::from_bytes([0x77; 16]);
    let row = fixture.device_row(account, owner, device, DeviceState::Active);
    let result = fixture
        .reg
        .commit(&[Change::PutDevice(row), Change::PutAnchors(too_many)]);
    assert_eq!(result, Err(StoreError::TooLarge("anchors")));
    let of_no_map = AnchorSet {
        operator: vec![KeyWindow {
            public: filler_signer(1),
            not_before: at(0),
            not_after: None,
            revoked_from: None,
        }],
        ..AnchorSet::empty()
    };
    assert_eq!(
        fixture.reg.commit(&[Change::PutAnchors(of_no_map)]),
        Err(StoreError::Corrupt("trusted keys without a map"))
    );
    assert_eq!(
        registry_digest(&fixture.reg).unwrap(),
        before,
        "the valid change before it was not written"
    );
    assert_eq!(fixture.reg.device(&device).unwrap(), None);
    let mut key = key_row(MetaGroupId::FIRST, KeyKind::Credential, 1);
    key.sealed = (0..16)
        .map(|n| {
            (
                VoterId::new(n),
                azlin_regbase::SealedBlob::from_slice(&[1]).unwrap(),
            )
        })
        .collect();
    assert!(fixture.reg.commit(&[Change::PutKeyEpoch(key)]).is_err());
}

/// S9A-07 `pages_are_bounded_and_stable`: every `*_page` returns at most `limit` rows, never more
/// than `PAGE_MAX`, in key order; paging with the last key as `after` visits every row exactly once; a
/// limit of 0 is refused and a limit above the maximum is clamped.
#[test]
fn s9a_07_pages_are_bounded_and_stable() {
    assert_eq!(PageLimit::new(0), Err(StoreError::BadPage));
    assert_eq!(PageLimit::new(1).unwrap().get(), 1);
    assert_eq!(PageLimit::new(PAGE_MAX).unwrap().get(), PAGE_MAX);
    assert_eq!(PageLimit::new(PAGE_MAX + 1).unwrap().get(), PAGE_MAX);
    assert_eq!(PageLimit::new(usize::MAX).unwrap().get(), PAGE_MAX);
    assert_eq!(PageLimit::MAX.get(), PAGE_MAX);

    let mut fixture = Fixture::business(1, 1);
    let account = fixture.account;
    // 2,300 members, devices and families of one account and 1,100 accounts
    let mut changes = Vec::new();
    let mut member_ids = vec![fixture.owner];
    for _ in 0..2_300 {
        let id = MemberId::from_bytes(fixture.rng.bytes::<16>());
        member_ids.push(id);
        changes.push(Change::PutMember(fixture.member_row(
            account,
            id,
            AccountRole::Member,
            MemberState::Active,
        )));
    }
    for i in 0..2_300 {
        let id = DeviceId::from_bytes(fixture.rng.bytes::<16>());
        let member = member_ids[i % member_ids.len()];
        let row = fixture.device_row(account, member, id, DeviceState::Active);
        let token = TokenHash::from_bytes(fixture.rng.bytes::<32>());
        let family = crate::family::first(
            account,
            member,
            id,
            FamilyId::from_bytes(fixture.rng.bytes::<16>()),
            token,
            day(0),
        );
        changes.push(Change::PutDevice(row));
        changes.push(Change::PutFamily(family));
    }
    for _ in 0..1_100 {
        let id = AccountId::from_bytes(fixture.rng.bytes::<16>());
        changes.push(Change::PutAccount(
            fixture.account_row(id, crate::base::AccountKind::Personal),
        ));
    }
    for n in 0..150u64 {
        changes.push(Change::PutRevocation(RevocationRow {
            subject: RevocationSubject::Family(FamilyId::from_bytes(fixture.rng.bytes::<16>())),
            at: day(n),
            reason: RevokeReason::Idle,
            prune_after: None,
        }));
    }
    for epoch in 1..=40 {
        changes.push(Change::PutKeyEpoch(key_row(
            MetaGroupId::FIRST,
            KeyKind::Credential,
            epoch,
        )));
    }
    fixture.reg.commit(&changes).unwrap();
    let reg = &fixture.reg;

    macro_rules! walk {
        ($name:literal, $limit:expr, $fetch:expr, $key:expr, $expected:expr) => {{
            let limit = PageLimit::new($limit).unwrap();
            let fetch = $fetch;
            let mut seen = Vec::new();
            let mut after = None;
            loop {
                let page = fetch(after.as_ref(), limit).unwrap();
                assert!(
                    page.len() <= limit.get() && page.len() <= PAGE_MAX,
                    "{}: {} rows",
                    $name,
                    page.len()
                );
                if page.is_empty() {
                    break;
                }
                let full = page.len() == limit.get();
                after = page.last().map($key);
                seen.extend(page.iter().map($key));
                if !full {
                    break;
                }
            }
            let mut sorted = seen.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(seen, sorted, "{}: every row once, in key order", $name);
            assert_eq!(seen.len(), $expected, "{}: complete", $name);
        }};
    }
    for limit in [1usize, 7, 999, 1000, 5000] {
        walk!(
            "members",
            limit,
            |a: Option<&MemberId>, l| reg.members_page(&account, a, l),
            |row: &crate::MemberRow| row.member,
            3 + 2_300
        );
        walk!(
            "devices",
            limit,
            |a: Option<&DeviceId>, l| reg.devices_page(&account, a, l),
            |row: &crate::DeviceRow| row.device,
            5 + 2_300
        );
        walk!(
            "families",
            limit,
            |a: Option<&FamilyId>, l| reg.families_page(&account, a, l),
            |row: &FamilyRow| row.family,
            2_300
        );
        walk!(
            "accounts",
            limit,
            |a: Option<&AccountId>, l| reg.accounts_page(a, l),
            |row: &crate::AccountRow| row.account,
            1 + 1_100
        );
        walk!(
            "revocations",
            limit,
            |a: Option<&RevocationSubject>, l| reg.revocations_page(a, l),
            |row: &RevocationRow| row.subject,
            150
        );
        walk!(
            "key epochs",
            limit,
            |a: Option<&KeyEpochKey>, l| reg.key_epochs_page(a, l),
            |row: &KeyEpochRow| KeyEpochKey::of(row),
            40
        );
    }
    // the other accounts have no members of this one
    assert!(reg
        .members_page(&AccountId::from_bytes([0xcc; 16]), None, PageLimit::MAX)
        .unwrap()
        .is_empty());
    // the work lists are bounded by their limit too
    let two = PageLimit::new(2).unwrap();
    assert!(reg.devices_hold_due(at(u64::MAX), two).unwrap().len() <= 2);
    assert!(reg.families_idle_before(day(10_000), two).unwrap().len() <= 2);
}
