//! The store seam of the user groups (planning/architecture.md section 5.3 `reg_group`,
//! `reg_group_member`, `reg_group_policy`): pages in key order, the overlay of a batch, the digest,
//! the dump, and the rules of `groups::group_changes`.

use azlin_keys::{Epoch, UnixTime};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, DayStart, MemberId, SealPublic, SealedBlob, UserGroupId,
};

use crate::canon::{Canon, Writer};
use crate::digest::{account_digest, registry_digest};
use crate::dump::{dump_account, load_dump, AccountDump, DUMP_MAGIC_GROUPS};
use crate::error::{ApplyError, CanonError, DumpError, Invariant, StoreError};
use crate::groups::{day_not_before, group_changes, GroupWrite};
use crate::policy::PolicyRest;
use crate::rows::{
    GroupKind, GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow, GroupState, MemberState,
};
use crate::store::{
    Change, GroupMemberKey, MemRegistry, Overlay, PageLimit, RegistryRead, RegistryStore,
    GROUPS_OF_MEMBER_MAX,
};
use crate::testkit::{filler_seal_key, CountingRead, Fixture};

fn gid(n: u8) -> UserGroupId {
    UserGroupId::from_bytes([n; 16])
}

fn blob(n: u8) -> SealedBlob {
    SealedBlob::from_slice(&[n, n]).unwrap()
}

fn group(account: AccountId, n: u8, parent: Option<u8>) -> GroupRow {
    GroupRow {
        account,
        group: gid(n),
        parent: parent.map(gid),
        kind: GroupKind::Department,
        state: GroupState::Active,
        ends_at: None,
        name_sealed: Some(blob(n)),
        key_epoch: Epoch::FIRST,
        key: None,
        log_seq: u64::from(n),
    }
}

fn membership(
    account: AccountId,
    n: u8,
    member: MemberId,
    by: MemberId,
    day: DayStart,
) -> GroupMemberRow {
    GroupMemberRow {
        account,
        group: gid(n),
        member,
        role: GroupRole::Member,
        added_by: by,
        added_at: day,
        expires_at: None,
        log_seq: 50 + u64::from(n),
    }
}

fn policy(account: AccountId, n: u8) -> GroupPolicyRow {
    GroupPolicyRow {
        account,
        group: gid(n),
        patch: PolicyRest::new(vec![n, 1, 2]).unwrap(),
        log_seq: 90 + u64::from(n),
    }
}

fn all_groups(r: &impl RegistryRead, account: &AccountId) -> Vec<UserGroupId> {
    r.groups_page(account, None, PageLimit::MAX)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect()
}

fn all_memberships(r: &impl RegistryRead, account: &AccountId) -> Vec<GroupMemberKey> {
    r.group_members_page(account, None, PageLimit::MAX)
        .unwrap()
        .iter()
        .map(GroupMemberKey::of)
        .collect()
}

/// A business fixture with three members and a second account, and some groups in the first.
struct World {
    fx: Fixture,
    account: AccountId,
    other: AccountId,
    owner: MemberId,
    a: MemberId,
    b: MemberId,
    c: MemberId,
    day: DayStart,
}

fn world() -> World {
    let mut fx = Fixture::business(0, 3);
    let account = fx.account;
    let owner = fx.owner;
    let (a, b, c) = (fx.members[0], fx.members[1], fx.members[2]);
    let day = fx.today;
    let other = AccountId::from_bytes([0x77; 16]);
    let other_row = fx.account_row(other, AccountKind::Business);
    fx.reg.seed(&[Change::PutAccount(other_row)]);
    World {
        fx,
        account,
        other,
        owner,
        a,
        b,
        c,
        day,
    }
}

fn populated() -> World {
    let mut w = world();
    let (account, other, owner, day) = (w.account, w.other, w.owner, w.day);
    let (a, b) = (w.a, w.b);
    w.fx.reg
        .commit(&[
            Change::PutGroup(group(account, 3, Some(1))),
            Change::PutGroup(group(account, 1, None)),
            Change::PutGroup(group(account, 2, Some(1))),
            Change::PutGroup(group(other, 1, None)),
            Change::PutGroupMember(membership(account, 3, a, owner, day)),
            Change::PutGroupMember(membership(account, 1, b, owner, day)),
            Change::PutGroupMember(membership(account, 3, b, owner, day)),
            Change::PutGroupMember(membership(other, 1, owner, owner, day)),
            Change::PutGroupPolicy(policy(account, 2)),
            Change::PutGroupPolicy(policy(account, 1)),
        ])
        .unwrap();
    w
}

// ---- the store ----------------------------------------------------------------------------------

#[test]
fn the_store_holds_groups_memberships_and_patches_in_key_order_for_each_account() {
    let w = populated();
    let reg = &w.fx.reg;
    assert_eq!(all_groups(reg, &w.account), vec![gid(1), gid(2), gid(3)]);
    assert_eq!(all_groups(reg, &w.other), vec![gid(1)]);
    assert_eq!(
        reg.group(&w.account, &gid(2)).unwrap().unwrap().parent,
        Some(gid(1))
    );
    assert!(reg.group(&w.account, &gid(9)).unwrap().is_none());
    assert!(reg
        .group(&AccountId::from_bytes([9; 16]), &gid(1))
        .unwrap()
        .is_none());

    let mut expected = vec![
        GroupMemberKey {
            group: gid(3),
            member: w.a,
        },
        GroupMemberKey {
            group: gid(1),
            member: w.b,
        },
        GroupMemberKey {
            group: gid(3),
            member: w.b,
        },
    ];
    expected.sort();
    assert_eq!(all_memberships(reg, &w.account), expected);
    assert_eq!(all_memberships(reg, &w.other).len(), 1);
    assert!(reg
        .group_member(&w.account, &gid(3), &w.a)
        .unwrap()
        .is_some());
    assert!(reg
        .group_member(&w.account, &gid(1), &w.a)
        .unwrap()
        .is_none());

    let patches: Vec<UserGroupId> = reg
        .group_policies_page(&w.account, None, PageLimit::MAX)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect();
    assert_eq!(patches, vec![gid(1), gid(2)]);
    assert!(reg.group_policy(&w.account, &gid(3)).unwrap().is_none());
    assert!(reg
        .group_policies_page(&w.other, None, PageLimit::MAX)
        .unwrap()
        .is_empty());
}

#[test]
fn a_page_of_groups_stops_at_its_limit_and_goes_on_after_its_last_row() {
    let w = populated();
    let reg = &w.fx.reg;
    let two = PageLimit::new(2).unwrap();
    let first = reg.groups_page(&w.account, None, two).unwrap();
    assert_eq!(first.len(), 2);
    let last = first.last().unwrap().group;
    let rest = reg.groups_page(&w.account, Some(&last), two).unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].group, gid(3));
    let after_all = reg.groups_page(&w.account, Some(&gid(3)), two).unwrap();
    assert!(after_all.is_empty());

    let keys = all_memberships(reg, &w.account);
    let page = reg.group_members_page(&w.account, None, two).unwrap();
    assert_eq!(page.len(), 2);
    let cursor = GroupMemberKey::of(&page[1]);
    assert_eq!(cursor, keys[1]);
    let rest = reg
        .group_members_page(&w.account, Some(&cursor), two)
        .unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(GroupMemberKey::of(&rest[0]), keys[2]);
}

#[test]
fn the_groups_of_a_member_are_its_rows_in_group_order() {
    let w = populated();
    let reg = &w.fx.reg;
    let of_b: Vec<UserGroupId> = reg
        .groups_of_member(&w.account, &w.b)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect();
    assert_eq!(of_b, vec![gid(1), gid(3)]);
    assert!(reg.groups_of_member(&w.account, &w.c).unwrap().is_empty());
    // another account's membership of the same group id is not this account's
    assert!(reg
        .groups_of_member(&w.account, &w.owner)
        .unwrap()
        .is_empty());
    assert_eq!(reg.groups_of_member(&w.other, &w.owner).unwrap().len(), 1);
}

#[test]
fn a_member_in_too_many_groups_is_too_large_and_is_not_cut() {
    let mut w = world();
    let (account, owner, day, a) = (w.account, w.owner, w.day, w.a);
    let mut changes = Vec::new();
    for n in 0..=GROUPS_OF_MEMBER_MAX {
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&(n as u64).to_be_bytes());
        bytes[15] = 1;
        let id = UserGroupId::from_bytes(bytes);
        let mut row = group(account, 1, None);
        row.group = id;
        changes.push(Change::PutGroup(row));
        let mut member = membership(account, 1, a, owner, day);
        member.group = id;
        changes.push(Change::PutGroupMember(member));
    }
    w.fx.reg.commit(&changes).unwrap();
    assert_eq!(
        w.fx.reg.groups_of_member(&account, &a),
        Err(StoreError::TooLarge("groups of a member"))
    );
    // the overlay says the same
    let overlay = Overlay::new(&w.fx.reg);
    assert_eq!(
        overlay.groups_of_member(&account, &a),
        Err(StoreError::TooLarge("groups of a member"))
    );
}

#[test]
fn a_membership_is_taken_out_of_both_directions_and_a_patch_is_removed() {
    let mut w = populated();
    let (account, b) = (w.account, w.b);
    w.fx.reg
        .commit(&[
            Change::DeleteGroupMember {
                account,
                group: gid(3),
                member: b,
            },
            Change::DeleteGroupPolicy {
                account,
                group: gid(1),
            },
        ])
        .unwrap();
    let reg = &w.fx.reg;
    assert!(reg.group_member(&account, &gid(3), &b).unwrap().is_none());
    assert_eq!(all_memberships(reg, &account).len(), 2);
    let of_b: Vec<UserGroupId> = reg
        .groups_of_member(&account, &b)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect();
    assert_eq!(of_b, vec![gid(1)]);
    assert!(reg.group_policy(&account, &gid(1)).unwrap().is_none());
    // a delete of what is not there changes nothing and is no error
    let mut again = reg.clone();
    again
        .commit(&[Change::DeleteGroupMember {
            account,
            group: gid(3),
            member: b,
        }])
        .unwrap();
    assert_eq!(
        registry_digest(&again).unwrap(),
        registry_digest(reg).unwrap()
    );
}

#[test]
fn a_row_written_again_replaces_the_row_of_its_key() {
    let mut w = populated();
    let (account, a, day) = (w.account, w.a, w.day);
    let mut changed = membership(account, 3, a, w.owner, day);
    changed.role = GroupRole::Admin;
    changed.expires_at = day.next();
    w.fx.reg
        .commit(&[Change::PutGroupMember(changed.clone())])
        .unwrap();
    assert_eq!(
        w.fx.reg.group_member(&account, &gid(3), &a).unwrap(),
        Some(changed)
    );
    assert_eq!(all_memberships(&w.fx.reg, &account).len(), 3);
    assert_eq!(w.fx.reg.groups_of_member(&account, &a).unwrap().len(), 1);
}

#[test]
fn the_reads_of_the_groups_are_counted_like_every_other_read() {
    let w = populated();
    let counting = CountingRead::new(&w.fx.reg);
    counting.group(&w.account, &gid(1)).unwrap();
    counting.groups_of_member(&w.account, &w.b).unwrap();
    counting
        .group_members_page(&w.account, None, PageLimit::MAX)
        .unwrap();
    let counts = counting.counts();
    assert_eq!(counts.get("group"), Some(&1));
    assert_eq!(counts.get("groups_of_member"), Some(&1));
    assert_eq!(counts.get("group_members_page"), Some(&1));
}

// ---- the overlay ---------------------------------------------------------------------------------

#[test]
fn an_overlay_sees_its_own_group_writes_and_leaves_its_base_alone() {
    let w = populated();
    let base_digest = registry_digest(&w.fx.reg).unwrap();
    let (account, owner, day, a, c) = (w.account, w.owner, w.day, w.a, w.c);
    let mut overlay = Overlay::new(&w.fx.reg);
    overlay.push(&[
        Change::PutGroup(group(account, 4, Some(2))),
        Change::PutGroupMember(membership(account, 4, c, owner, day)),
        Change::DeleteGroupMember {
            account,
            group: gid(3),
            member: a,
        },
        Change::PutGroupPolicy(policy(account, 4)),
        Change::DeleteGroupPolicy {
            account,
            group: gid(1),
        },
    ]);
    assert_eq!(
        all_groups(&overlay, &account),
        vec![gid(1), gid(2), gid(3), gid(4)]
    );
    assert!(overlay.group(&account, &gid(4)).unwrap().is_some());
    assert!(overlay
        .group_member(&account, &gid(4), &c)
        .unwrap()
        .is_some());
    assert!(overlay
        .group_member(&account, &gid(3), &a)
        .unwrap()
        .is_none());
    assert!(overlay.groups_of_member(&account, &a).unwrap().is_empty());
    let of_c: Vec<UserGroupId> = overlay
        .groups_of_member(&account, &c)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect();
    assert_eq!(of_c, vec![gid(4)]);
    assert_eq!(all_memberships(&overlay, &account).len(), 3);
    assert!(overlay.group_policy(&account, &gid(1)).unwrap().is_none());
    let patches: Vec<UserGroupId> = overlay
        .group_policies_page(&account, None, PageLimit::MAX)
        .unwrap()
        .iter()
        .map(|row| row.group)
        .collect();
    assert_eq!(patches, vec![gid(2), gid(4)]);
    // another account is not touched
    assert_eq!(all_groups(&overlay, &w.other), vec![gid(1)]);
    // the base is as it was
    assert_eq!(registry_digest(&w.fx.reg).unwrap(), base_digest);
    // and committing the changes to a copy gives what the overlay showed
    let mut copy = w.fx.reg.clone();
    copy.commit(&overlay.into_changes()).unwrap();
    assert_eq!(all_groups(&copy, &account).len(), 4);
    assert!(copy.group_member(&account, &gid(3), &a).unwrap().is_none());
}

#[test]
fn an_overlay_page_of_memberships_merges_with_the_base_in_key_order() {
    let w = populated();
    let (account, owner, day, c) = (w.account, w.owner, w.day, w.c);
    let mut overlay = Overlay::new(&w.fx.reg);
    overlay.push(&[
        Change::PutGroupMember(membership(account, 2, c, owner, day)),
        Change::DeleteGroupMember {
            account,
            group: gid(1),
            member: w.b,
        },
    ]);
    let mut expected = vec![
        GroupMemberKey {
            group: gid(3),
            member: w.a,
        },
        GroupMemberKey {
            group: gid(3),
            member: w.b,
        },
        GroupMemberKey {
            group: gid(2),
            member: c,
        },
    ];
    expected.sort();
    assert_eq!(all_memberships(&overlay, &account), expected);
    // in pages of one, the same rows come in the same order
    let one = PageLimit::ONE;
    let mut seen = Vec::new();
    let mut cursor: Option<GroupMemberKey> = None;
    loop {
        let page = overlay
            .group_members_page(&account, cursor.as_ref(), one)
            .unwrap();
        match page.last() {
            Some(row) => {
                cursor = Some(GroupMemberKey::of(row));
                seen.push(GroupMemberKey::of(row));
            }
            None => break,
        }
    }
    assert_eq!(seen, expected);
}

// ---- the digest ----------------------------------------------------------------------------------

#[test]
fn a_group_changes_the_digest_of_its_own_account_and_of_no_other() {
    // the golden digests of s9a_08 hold the format of an account without groups
    let w = world();
    let without = account_digest(&w.fx.reg, &w.account).unwrap();
    let mut with = w.fx.reg.clone();
    with.commit(&[Change::PutGroup(group(w.account, 1, None))])
        .unwrap();
    assert_ne!(account_digest(&with, &w.account).unwrap(), without);
    // the other account's digest does not move
    assert_eq!(
        account_digest(&with, &w.other).unwrap(),
        account_digest(&w.fx.reg, &w.other).unwrap()
    );
    // a group of the other account does not move this one's
    let mut elsewhere = w.fx.reg.clone();
    elsewhere
        .commit(&[Change::PutGroup(group(w.other, 1, None))])
        .unwrap();
    assert_eq!(account_digest(&elsewhere, &w.account).unwrap(), without);
    assert_ne!(
        registry_digest(&with).unwrap(),
        registry_digest(&w.fx.reg).unwrap()
    );
}

#[test]
fn the_digest_does_not_depend_on_the_order_the_group_rows_were_written_in() {
    let w = populated();
    let mut again = world().fx.reg;
    let (account, other, owner, day) = (w.account, w.other, w.owner, w.day);
    // the same rows, backwards (the members are the same: the fixture is seeded)
    again
        .commit(&[
            Change::PutGroupPolicy(policy(account, 1)),
            Change::PutGroupPolicy(policy(account, 2)),
            Change::PutGroupMember(membership(other, 1, owner, owner, day)),
            Change::PutGroupMember(membership(account, 3, w.b, owner, day)),
            Change::PutGroupMember(membership(account, 1, w.b, owner, day)),
            Change::PutGroupMember(membership(account, 3, w.a, owner, day)),
            Change::PutGroup(group(other, 1, None)),
            Change::PutGroup(group(account, 2, Some(1))),
            Change::PutGroup(group(account, 1, None)),
            Change::PutGroup(group(account, 3, Some(1))),
        ])
        .unwrap();
    assert_eq!(
        registry_digest(&again).unwrap(),
        registry_digest(&w.fx.reg).unwrap()
    );
}

#[test]
fn every_field_of_every_group_table_is_in_the_digest() {
    let w = populated();
    let base = account_digest(&w.fx.reg, &w.account).unwrap();
    let (account, owner, day) = (w.account, w.owner, w.day);
    let mut changed: Vec<Change> = Vec::new();

    let mut row = group(account, 2, Some(1));
    row.parent = None;
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.kind = GroupKind::Team;
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.state = GroupState::Archived;
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.ends_at = day.next();
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.name_sealed = None;
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.key_epoch = Epoch::FIRST.next().unwrap();
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.key = Some(filler_seal_key(9));
    changed.push(Change::PutGroup(row));
    let mut row = group(account, 2, Some(1));
    row.log_seq += 1;
    changed.push(Change::PutGroup(row));

    let mut row = membership(account, 3, w.a, owner, day);
    row.role = GroupRole::Owner;
    changed.push(Change::PutGroupMember(row));
    let mut row = membership(account, 3, w.a, owner, day);
    row.added_by = w.b;
    changed.push(Change::PutGroupMember(row));
    let mut row = membership(account, 3, w.a, owner, day);
    row.added_at = day.next().unwrap();
    changed.push(Change::PutGroupMember(row));
    let mut row = membership(account, 3, w.a, owner, day);
    row.expires_at = day.next();
    changed.push(Change::PutGroupMember(row));
    let mut row = membership(account, 3, w.a, owner, day);
    row.log_seq += 1;
    changed.push(Change::PutGroupMember(row));

    let mut row = policy(account, 2);
    row.patch = PolicyRest::new(vec![9, 9]).unwrap();
    changed.push(Change::PutGroupPolicy(row));
    let mut row = policy(account, 2);
    row.log_seq += 1;
    changed.push(Change::PutGroupPolicy(row));

    for (n, change) in changed.into_iter().enumerate() {
        let mut copy = w.fx.reg.clone();
        copy.commit(&[change]).unwrap();
        assert_ne!(
            account_digest(&copy, &account).unwrap(),
            base,
            "change {n} is not in the digest"
        );
    }
}

// ---- the dump ------------------------------------------------------------------------------------

#[test]
fn an_account_with_groups_moves_whole_and_with_its_own_magic() {
    let w = populated();
    let dump = dump_account(&w.fx.reg, &w.account).unwrap();
    assert_eq!(dump.groups.len(), 3);
    assert_eq!(dump.group_members.len(), 3);
    assert_eq!(dump.group_policies.len(), 2);
    assert_eq!(dump.digest, account_digest(&w.fx.reg, &w.account).unwrap());

    let bytes = dump.to_bytes();
    assert!(bytes
        .windows(DUMP_MAGIC_GROUPS.len())
        .any(|part| part == DUMP_MAGIC_GROUPS.as_bytes()));
    let read = AccountDump::from_bytes(&bytes).unwrap();
    assert_eq!(read, dump);

    let mut target = MemRegistry::new();
    load_dump(&mut target, &read).unwrap();
    assert_eq!(
        account_digest(&target, &w.account).unwrap(),
        dump.digest,
        "the same rows after the move"
    );
    assert_eq!(
        all_groups(&target, &w.account),
        all_groups(&w.fx.reg, &w.account)
    );
    assert_eq!(
        all_memberships(&target, &w.account),
        all_memberships(&w.fx.reg, &w.account)
    );
    // the other account's groups did not come along
    assert!(all_groups(&target, &w.other).is_empty());
    // loading it again is refused: nothing is overwritten
    assert_eq!(load_dump(&mut target, &read), Err(DumpError::Exists));
}

#[test]
fn a_dump_without_groups_is_the_bytes_it_always_was() {
    let w = world();
    let dump = dump_account(&w.fx.reg, &w.account).unwrap();
    assert!(
        dump.groups.is_empty() && dump.group_members.is_empty() && dump.group_policies.is_empty()
    );
    let bytes = dump.to_bytes();
    assert!(!bytes
        .windows(DUMP_MAGIC_GROUPS.len())
        .any(|part| part == DUMP_MAGIC_GROUPS.as_bytes()));
    assert_eq!(AccountDump::from_bytes(&bytes).unwrap(), dump);
}

#[test]
fn the_magic_of_the_groups_with_no_group_row_is_not_a_canonical_dump() {
    let w = world();
    let dump = dump_account(&w.fx.reg, &w.account).unwrap();
    // the same dump with the groups magic and three empty sections written by hand
    let plain = dump.to_bytes();
    let old = crate::dump::DUMP_MAGIC.as_bytes();
    let new = DUMP_MAGIC_GROUPS.as_bytes();
    let head = plain
        .windows(old.len())
        .position(|part| part == old)
        .unwrap();
    let mut forged = plain[..head].to_vec();
    forged.extend_from_slice(new);
    forged.extend_from_slice(&plain[head + old.len()..plain.len() - Hash48::LEN]);
    // three empty sections, in the codec of an empty list
    let mut empty = Writer::new();
    Vec::<GroupRow>::new().put(&mut empty);
    Vec::<GroupMemberRow>::new().put(&mut empty);
    Vec::<GroupPolicyRow>::new().put(&mut empty);
    forged.extend_from_slice(empty.as_bytes());
    forged.extend_from_slice(dump.digest.as_bytes());
    // both magics have the same length, so the rest reads as a dump: only the magic is refused
    assert_eq!(
        AccountDump::from_bytes(&forged),
        Err(DumpError::Malformed(CanonError::BadValue("dump magic")))
    );
}

#[test]
fn a_dump_with_a_row_of_another_account_or_a_changed_row_is_refused() {
    let w = populated();
    let dump = dump_account(&w.fx.reg, &w.account).unwrap();

    let mut foreign = dump.clone();
    foreign.groups[0].account = w.other;
    foreign.digest = foreign.rows_digest();
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &foreign),
        Err(DumpError::ForeignRow)
    );

    let mut foreign = dump.clone();
    foreign.group_members[0].account = w.other;
    foreign.digest = foreign.rows_digest();
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &foreign),
        Err(DumpError::ForeignRow)
    );

    let mut foreign = dump.clone();
    foreign.group_policies[0].account = w.other;
    foreign.digest = foreign.rows_digest();
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &foreign),
        Err(DumpError::ForeignRow)
    );

    let mut changed = dump.clone();
    changed.groups[0].log_seq += 1;
    assert_eq!(
        load_dump(&mut MemRegistry::new(), &changed),
        Err(DumpError::DigestMismatch)
    );
}

// ---- the writes of the team log ------------------------------------------------------------------

fn create(w: &World, n: u8, parent: Option<u8>) -> GroupWrite {
    GroupWrite::Group {
        account: w.account,
        group: gid(n),
        parent: parent.map(gid),
        name_sealed: Some(blob(n)),
        log_seq: 10 + u64::from(n),
    }
}

fn key(w: &World, n: u8, key: SealPublic, key_epoch: Epoch) -> GroupWrite {
    GroupWrite::Key {
        account: w.account,
        group: gid(n),
        key,
        key_epoch,
        log_seq: 40,
    }
}

impl World {
    /// Applies the changes of one write to the registry, as the dispatcher would.
    fn apply(&mut self, write: &GroupWrite) -> Result<Vec<Change>, ApplyError> {
        let changes = group_changes(&self.fx.reg, write)?;
        self.fx.reg.commit(&changes).unwrap();
        Ok(changes)
    }
}

#[test]
fn a_new_group_is_an_active_department_without_a_key() {
    let mut w = world();
    w.apply(&create(&w, 1, None)).unwrap();
    let row = w.fx.reg.group(&w.account, &gid(1)).unwrap().unwrap();
    assert_eq!(row.kind, GroupKind::Department);
    assert_eq!(row.state, GroupState::Active);
    assert_eq!(row.ends_at, None);
    assert_eq!((row.key_epoch, row.key), (Epoch::FIRST, None));
    assert_eq!(row.log_seq, 11);
    assert_eq!(row.name_sealed, Some(blob(1)));
}

#[test]
fn a_group_needs_its_account_and_its_parent() {
    let mut w = world();
    let stranger = AccountId::from_bytes([0x55; 16]);
    let mut write = create(&w, 1, None);
    if let GroupWrite::Group { account, .. } = &mut write {
        *account = stranger;
    }
    assert_eq!(
        group_changes(&w.fx.reg, &write),
        Err(ApplyError::Invariant(Invariant::new(
            "group_without_account"
        )))
    );
    assert_eq!(
        group_changes(&w.fx.reg, &create(&w, 2, Some(1))),
        Err(ApplyError::Invariant(Invariant::new(
            "group_parent_missing"
        )))
    );
    w.apply(&create(&w, 1, None)).unwrap();
    assert!(group_changes(&w.fx.reg, &create(&w, 2, Some(1))).is_ok());
}

#[test]
fn a_move_or_a_rename_keeps_the_facts_and_the_key_epoch_of_the_group() {
    let mut w = world();
    w.apply(&create(&w, 1, None)).unwrap();
    w.apply(&create(&w, 2, None)).unwrap();
    let ends = w.day.next();
    w.apply(&GroupWrite::Facts {
        account: w.account,
        group: gid(2),
        kind: GroupKind::Project,
        state: GroupState::Archived,
        ends_at: ends,
        log_seq: 30,
    })
    .unwrap();
    let second = Epoch::FIRST.next().unwrap();
    w.apply(&key(&w, 2, filler_seal_key(4), second)).unwrap();
    // a move under group 1 with a new name
    let write = GroupWrite::Group {
        account: w.account,
        group: gid(2),
        parent: Some(gid(1)),
        name_sealed: None,
        log_seq: 31,
    };
    w.apply(&write).unwrap();
    let row = w.fx.reg.group(&w.account, &gid(2)).unwrap().unwrap();
    assert_eq!(row.parent, Some(gid(1)));
    assert_eq!(row.name_sealed, None);
    assert_eq!(row.log_seq, 31);
    assert_eq!(row.kind, GroupKind::Project);
    assert_eq!(row.state, GroupState::Archived);
    assert_eq!(row.ends_at, ends);
    assert_eq!(
        (row.key_epoch, row.key),
        (second, Some(filler_seal_key(4))),
        "a move does not touch the key"
    );
}

#[test]
fn a_group_gets_its_key_and_the_next_one_replaces_it() {
    let mut w = world();
    let second = Epoch::FIRST.next().unwrap();
    assert_eq!(
        group_changes(&w.fx.reg, &key(&w, 1, filler_seal_key(4), Epoch::FIRST)),
        Err(ApplyError::Invariant(Invariant::new(
            "group_key_without_group"
        )))
    );
    w.apply(&create(&w, 1, None)).unwrap();
    for (seed, number) in [(4, Epoch::FIRST), (5, second)] {
        w.apply(&key(&w, 1, filler_seal_key(seed), number)).unwrap();
        let row = w.fx.reg.group(&w.account, &gid(1)).unwrap().unwrap();
        assert_eq!(
            (row.key, row.key_epoch),
            (Some(filler_seal_key(seed)), number)
        );
        assert_eq!(row.name_sealed, Some(blob(1)), "the rest stays");
        assert_eq!(row.log_seq, 40);
    }
}

#[test]
fn the_facts_of_a_group_the_registry_does_not_hold_are_a_broken_invariant() {
    let w = world();
    let write = GroupWrite::Facts {
        account: w.account,
        group: gid(5),
        kind: GroupKind::Team,
        state: GroupState::Active,
        ends_at: None,
        log_seq: 1,
    };
    assert_eq!(
        group_changes(&w.fx.reg, &write),
        Err(ApplyError::Invariant(Invariant::new(
            "group_facts_without_group"
        )))
    );
}

fn member_write(w: &World, n: u8, member: MemberId, present: bool) -> GroupWrite {
    GroupWrite::Member {
        account: w.account,
        group: gid(n),
        member,
        present,
        added_by: w.owner,
        added_at: w.day,
        log_seq: 40,
    }
}

#[test]
fn a_member_is_put_into_a_group_once_with_the_plain_role_and_no_end() {
    let mut w = world();
    w.apply(&create(&w, 1, None)).unwrap();
    let put = member_write(&w, 1, w.a, true);
    let changes = w.apply(&put).unwrap();
    assert_eq!(changes.len(), 1);
    let row =
        w.fx.reg
            .group_member(&w.account, &gid(1), &w.a)
            .unwrap()
            .unwrap();
    assert_eq!(row.role, GroupRole::Member);
    assert_eq!(row.expires_at, None);
    assert_eq!(row.added_by, w.owner);
    assert_eq!(row.added_at, w.day);
    // again: nothing changes, and the role the row has now is kept
    w.apply(&GroupWrite::Role {
        account: w.account,
        group: gid(1),
        member: w.a,
        role: GroupRole::Admin,
        expires_at: w.day.next(),
        log_seq: 41,
    })
    .unwrap();
    assert!(group_changes(&w.fx.reg, &put).unwrap().is_empty());
    let kept =
        w.fx.reg
            .group_member(&w.account, &gid(1), &w.a)
            .unwrap()
            .unwrap();
    assert_eq!(kept.role, GroupRole::Admin);
    assert_eq!(kept.expires_at, w.day.next());
    assert_eq!(kept.log_seq, 41);
    assert_eq!(
        kept.added_by, w.owner,
        "the role entry is not the one that put it in"
    );
}

#[test]
fn only_a_group_and_a_member_the_registry_holds_can_be_put_together() {
    let mut w = world();
    assert_eq!(
        group_changes(&w.fx.reg, &member_write(&w, 1, w.a, true)),
        Err(ApplyError::Invariant(Invariant::new(
            "group_member_without_group"
        )))
    );
    w.apply(&create(&w, 1, None)).unwrap();
    let stranger = MemberId::from_bytes([0x66; 16]);
    assert_eq!(
        group_changes(&w.fx.reg, &member_write(&w, 1, stranger, true)),
        Err(ApplyError::Invariant(Invariant::new(
            "group_member_without_member"
        )))
    );
    // a member of another account is a stranger to this one
    let outsider =
        w.fx.add_member(w.other, AccountRole::Member, MemberState::Active);
    assert_eq!(
        group_changes(&w.fx.reg, &member_write(&w, 1, outsider, true)),
        Err(ApplyError::Invariant(Invariant::new(
            "group_member_without_member"
        )))
    );
    assert!(group_changes(&w.fx.reg, &member_write(&w, 1, w.a, true)).is_ok());
}

#[test]
fn a_member_taken_out_is_deleted_and_taking_out_one_that_is_not_in_changes_nothing() {
    let mut w = world();
    w.apply(&create(&w, 1, None)).unwrap();
    assert!(group_changes(&w.fx.reg, &member_write(&w, 1, w.a, false))
        .unwrap()
        .is_empty());
    w.apply(&member_write(&w, 1, w.a, true)).unwrap();
    let out = w.apply(&member_write(&w, 1, w.a, false)).unwrap();
    assert_eq!(
        out,
        vec![Change::DeleteGroupMember {
            account: w.account,
            group: gid(1),
            member: w.a,
        }]
    );
    assert!(w
        .fx
        .reg
        .group_member(&w.account, &gid(1), &w.a)
        .unwrap()
        .is_none());
}

#[test]
fn a_role_is_set_only_on_a_membership_that_exists() {
    let w = world();
    let write = GroupWrite::Role {
        account: w.account,
        group: gid(1),
        member: w.a,
        role: GroupRole::Owner,
        expires_at: None,
        log_seq: 3,
    };
    assert_eq!(
        group_changes(&w.fx.reg, &write),
        Err(ApplyError::Invariant(Invariant::new(
            "group_role_without_member"
        )))
    );
}

#[test]
fn a_policy_patch_is_written_and_removed_as_the_log_says() {
    let mut w = world();
    let patch = PolicyRest::new(vec![4, 5, 6]).unwrap();
    let set = GroupWrite::Policy {
        account: w.account,
        group: gid(1),
        patch: Some(patch.clone()),
        log_seq: 60,
    };
    assert_eq!(
        group_changes(&w.fx.reg, &set),
        Err(ApplyError::Invariant(Invariant::new(
            "group_policy_without_group"
        )))
    );
    w.apply(&create(&w, 1, None)).unwrap();
    w.apply(&set).unwrap();
    let held = w.fx.reg.group_policy(&w.account, &gid(1)).unwrap().unwrap();
    assert_eq!(held.patch, patch);
    assert_eq!(held.log_seq, 60);
    let clear = GroupWrite::Policy {
        account: w.account,
        group: gid(1),
        patch: None,
        log_seq: 61,
    };
    let removed = w.apply(&clear).unwrap();
    assert_eq!(removed.len(), 1);
    assert!(w
        .fx
        .reg
        .group_policy(&w.account, &gid(1))
        .unwrap()
        .is_none());
    assert!(group_changes(&w.fx.reg, &clear).unwrap().is_empty());
}

#[test]
fn the_writes_of_one_batch_see_each_other_through_an_overlay() {
    let w = world();
    let mut overlay = Overlay::new(&w.fx.reg);
    for write in [
        create(&w, 1, None),
        create(&w, 2, Some(1)),
        member_write(&w, 2, w.a, true),
        GroupWrite::Role {
            account: w.account,
            group: gid(2),
            member: w.a,
            role: GroupRole::Admin,
            expires_at: None,
            log_seq: 70,
        },
    ] {
        let changes = group_changes(&overlay, &write).unwrap();
        overlay.push(&changes);
    }
    let row = overlay
        .group_member(&w.account, &gid(2), &w.a)
        .unwrap()
        .unwrap();
    assert_eq!(row.role, GroupRole::Admin);
    assert_eq!(overlay.changes().len(), 4);
    // the base saw none of it
    assert!(w.fx.reg.group(&w.account, &gid(1)).unwrap().is_none());
}

#[test]
fn an_end_is_the_first_day_start_at_or_after_the_stamp() {
    let day = DayStart::of(UnixTime::from_secs(1_800_000_000));
    assert_eq!(day_not_before(day.start()), Some(day));
    let later = UnixTime::from_secs(day.start().as_secs() + 1);
    assert_eq!(day_not_before(later), day.next());
    let almost = UnixTime::from_secs(day.start().as_secs() + 86_399);
    assert_eq!(day_not_before(almost), day.next());
}
