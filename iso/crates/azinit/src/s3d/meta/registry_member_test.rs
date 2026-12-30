//! The paper that says who somebody is in his account. The leader is a real one, with the keys of the group.

use azlin_chain::{RestoreSig, RestoreSigner};
use azlin_creds::Assertion;
use azlin_regbase::{AccountRole, MemberId, Place, UserGroupId};
use azlin_registry::restore::Plan;
use azlin_registry::sync_rows::{SyncRowKey, CLUSTER};
use azlin_registry::testkit::Fixture;
use azlin_registry::{
    AccountRow, AccountState, Change, DeviceState, MemRegistry, MemberState, RegistryStore,
};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_teamlog::Op;

use super::super::bed_tests::{opened_by, Opened, DEVICE, NOW, TEN_MINUTES};
use super::super::issue::Signs;
use super::super::leader_tests::Leader;
use super::*;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const SALES: UserGroupId = UserGroupId::from_bytes([5; 16]);
const LEGAL: UserGroupId = UserGroupId::from_bytes([6; 16]);

/// Anna, who has made two groups and is in one of them.
fn anna() -> Opened {
    let mut anna = opened_by(ANNA);
    for group in [SALES, LEGAL] {
        anna.signs(Op::GroupCreate {
            group,
            parent: None,
        });
    }
    anna.signs(Op::GroupMember {
        group: SALES,
        member: ANNA,
        present: true,
    });
    anna
}

async fn asks(leader: &Leader, known: &Known) -> Paper {
    let asked = AskedPaper::of(known);
    assert_member(leader, &asked).await.unwrap()
}

/// RED when a fact comes from the credential, which can be hours old, and not from the rows of today: she got hers before
/// she was in a group.
#[tokio::test]
async fn the_paper_says_who_somebody_is_by_the_rows_of_today() {
    let (leader, anna) = (Leader::founded().await, anna());
    leader.commit(&anna.rows);
    assert_ne!(anna.owner.place, anna.end, "her credential is an older one");
    let entries = leader.entries();
    let Paper::Signed { paper, until } = asks(&leader, &anna.owner).await else {
        panic!("she is an owner with a laptop");
    };
    let paper = Assertion::decode(&paper).unwrap();
    let who = anna.owner.who;
    let row = leader.look(|rows| rows.device(&DEVICE)).await;
    let key = row.unwrap().unwrap().keys.signer().unwrap().id();
    let told = AssertionClaims {
        account: who.account,
        member: ANNA,
        device: DEVICE,
        role: AccountRole::Owner,
        groups: vec![SALES],
        issued: LeaderTime::from_secs(NOW),
        expires: LeaderTime::from_secs(NOW + TEN_MINUTES),
        holder: key,
        place: anna.end,
    };
    assert_eq!(paper.claims(), &told);
    assert_eq!(until, NOW + TEN_MINUTES);
    let open = leader.keys.open().await.unwrap();
    assert_eq!(paper.certificate().cred_pub.id(), open);
    assert_eq!(leader.entries(), entries, "a paper changes nothing");
}

/// The storage came back from a copy. The meeting that Anna shows the paper to asks which history her place belongs to. RED
/// when the leader says "it was never set back".
#[tokio::test]
async fn after_a_restore_of_the_storage_the_paper_names_it() {
    let (leader, anna) = (Leader::founded().await, anna());
    let number = RestoreEpoch::new(NOW - 1);
    let mut store = MemRegistry::new();
    store.commit(&anna.rows).unwrap();
    let plan = Plan::read(&store, number, LeaderTime::from_secs(NOW - 1)).unwrap();
    let signed = RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::ZERO,
        sig: vec![1; 48],
    };
    plan.write(&mut store, vec![signed]).unwrap();
    let record = store.sync_row(&CLUSTER, &SyncRowKey::Signed(number));
    let mut rows = anna.rows.clone();
    rows.push(Change::PutSyncRow(record.unwrap().unwrap()));
    leader.commit(&rows);
    let Paper::Signed { paper, .. } = asks(&leader, &anna.owner).await else {
        panic!("she is an owner with a laptop");
    };
    let paper = Assertion::decode(&paper).unwrap();
    let place = Place {
        restores: number,
        ..anna.end
    };
    assert_eq!(paper.claims().place, place);
}

/// The connection of the laptop is open and its credential is good for minutes more. RED when one of these gets a paper
/// that says "Anna is an owner" to a meeting.
#[tokio::test]
async fn whoever_was_taken_out_gets_no_paper() {
    let (leader, anna) = (Leader::founded().await, anna());
    let who = anna.owner.who;
    leader.commit(&anna.rows);
    let base = Fixture::new();
    let device = |state| Change::PutDevice(base.device_row(who.account, ANNA, DEVICE, state));
    let member = |state| {
        let row = base.member_row(who.account, ANNA, AccountRole::Owner, state);
        Change::PutMember(row)
    };
    let row = leader.look(move |rows| rows.account(&who.account)).await;
    let row = row.unwrap().unwrap();
    let account = |state| {
        let row = row.clone();
        Change::PutAccount(AccountRow { state, ..row })
    };
    for (what, out, back) in [
        (
            "the laptop",
            device(DeviceState::Revoked),
            device(DeviceState::Active),
        ),
        (
            "Anna",
            member(MemberState::Removed),
            member(MemberState::Active),
        ),
        (
            "Anna for a while",
            member(MemberState::Suspended),
            member(MemberState::Active),
        ),
        (
            "the account",
            account(AccountState::Locked),
            account(AccountState::Writable),
        ),
    ] {
        leader.commit(&[out]);
        assert_eq!(asks(&leader, &anna.owner).await, Paper::MayNot, "{what}");
        leader.commit(&[back]);
        let said = asks(&leader, &anna.owner).await;
        assert!(matches!(said, Paper::Signed { .. }), "{what}: {said:?}");
    }

    leader.days_later(1);
    let said = asks(&leader, &anna.owner).await;
    assert_eq!(said, Paper::MayNot, "her credential ran out");
}

/// The paper names a device, and whoever shows it signs with the key of that device. RED when an app gets one: it has no
/// device, and the paper would name something that nobody checks.
#[tokio::test]
async fn whoever_has_no_device_gets_no_paper() {
    let (leader, anna) = (Leader::founded().await, anna());
    leader.commit(&anna.rows);
    let mut without = anna.owner.clone();
    without.who.device = None;
    assert_eq!(asks(&leader, &without).await, Paper::MayNot);
}

/// RED when "I cannot read it" becomes a paper, and also when it becomes "you may not": then the laptop of somebody who is
/// a member is told that he was taken out.
#[tokio::test]
async fn rows_that_cannot_be_read_are_neither_yes_nor_no() {
    let (leader, anna) = (Leader::founded().await, anna());
    leader.commit(&anna.rows);
    let broken = "update reg_member set row = x'00'";
    leader.sm.lock().conn.execute_batch(broken).unwrap();
    let said = assert_member(&leader, &AskedPaper::of(&anna.owner)).await;
    assert!(matches!(said, Err(NodeError::Internal(_))), "{said:?}");
}
