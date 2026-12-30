//! The leader's own work: the keys of the group, from the first one to the end of an old one, and what is due because time went by.

use azlin_proto::keys::Seed;
use azlin_regbase::{DayStart, KeyEpoch, LeaderTime, VoterId};
use azlin_registry::entries::LogMark;
use azlin_registry::rows::{DeviceState, KeyState};
use azlin_registry::testkit::Fixture;
use azlin_registry::Change;
use azlin_seams::Hash48;

use super::super::issue::Signs;
use super::super::leader_tests::{Leader, DAY, T0};
use super::super::look::look;
use super::*;
use crate::s3d::keyholder::bed::Says;

/// What the row of the credential key with this number says.
fn state_of(leader: &Leader, number: u32) -> KeyState {
    let rows = leader.key_rows();
    let mut rows = rows.of_kind(KeyKind::Credential);
    let row = rows.find(|row| row.epoch == KeyEpoch::new(number));
    row.unwrap().state
}

const QUIET: Report = Report {
    needs: Vec::new(),
    faults: Vec::new(),
};

#[tokio::test]
async fn a_new_group_can_sign_after_one_look_and_then_logs_no_more() {
    let mut leader = Leader::new().await;
    let entries = leader.entries();
    let report = look_after_keys(&leader, &leader.keys).await;
    assert_eq!(report.needs, [OperatorNeed::FirstIdentity]);
    assert_eq!(leader.entries(), entries, "nobody has named a key yet");
    leader.name_a_new_identity().await;
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    leader.keys.open().await.unwrap();
    let entries = leader.entries();
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(leader.entries(), entries);
}

#[tokio::test]
async fn the_next_key_waits_until_the_day_of_the_old_one_is_over() {
    let mut leader = Leader::new().await;
    leader.name_a_new_identity().await;
    look_after_keys(&leader, &leader.keys).await;
    let old = leader.keys.open().await.unwrap();
    leader.days_later(24);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(state_of(&leader, 2), KeyState::Probed);
    assert_eq!(leader.keys.open().await.unwrap(), old, "the new one waits");
    leader.days_later(30);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_ne!(leader.keys.open().await.unwrap(), old);
    // a credential of the old key may still be shown for half a day
    assert_eq!(state_of(&leader, 1), KeyState::Previous);
    leader.days_later(31);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(state_of(&leader, 1), KeyState::Retired);
}

/// Server 2 has answered while server 1 did not lead. Now it is switched off, server 1 leads, and the group gets its keys and later the next
/// one.
#[tokio::test]
async fn a_server_that_leads_since_now_seals_to_one_that_is_away() {
    let mut leader = Leader::new().await;
    let second = Seed::generate();
    leader.let_in(2, &second).await;
    leader.name_a_new_identity().await;
    let entries = leader.entries();
    let there = Says::of(&[(2, &second)]);
    let report = look_at_keys(&leader, &there, &leader.keys, Role::Follows).await;
    assert_eq!(report, QUIET);
    assert_eq!(leader.entries(), entries, "it asks and logs nothing");
    let nobody = Says::of(&[]);
    for (day, credential_keys) in [(0, 1), (24, 2)] {
        leader.days_later(day);
        let report = look_at_keys(&leader, &nobody, &leader.keys, Role::Leads).await;
        assert_eq!(report, QUIET, "day {day}");
        let rows = leader.key_rows();
        for kind in [KeyKind::Identity, KeyKind::Credential] {
            assert!(rows.of_kind(kind).all(|row| {
                let mut copies = row.sealed.iter();
                copies.any(|(voter, _)| *voter == VoterId::new(2))
            }));
        }
        assert_eq!(rows.of_kind(KeyKind::Credential).count(), credential_keys);
    }
}

/// The entry that says "it failed" is applied like every other one. Without a word in the report nobody would hear of it.
#[tokio::test]
async fn the_operator_hears_of_a_key_that_failed_its_trial() {
    let leader = Leader::founded().await;
    leader.days_later(24);
    let made = leader.keys.step(Step::NextKey, leader.now()).await;
    let failed = KeyCmd::ProbeFailed {
        epoch: KeyEpoch::new(2),
        why: KeyFailure::SealOpenFailed,
    };
    for cmd in [made.unwrap(), failed] {
        assert_eq!(leader.log_key(cmd).await.unwrap(), KeyOutcome::Done);
    }
    let report = look_after_keys(&leader, &leader.keys).await;
    assert!(report.needs.is_empty(), "{report:?}");
    let [said] = report.faults.as_slice() else {
        panic!("{report:?}");
    };
    assert!(
        said.contains("number 2") && said.contains("does not open"),
        "{said}"
    );
    // another one is made, it works, and the fault is over
    leader.days_later(25);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(state_of(&leader, 3), KeyState::Probed);
}

/// The next key is due on day 24. With a clock that is wrong its certificate would have the wrong days, so nobody makes one until the clock is
/// right. The operator hears of the clock from the clock, and not from here.
#[tokio::test]
async fn a_leader_that_does_not_know_the_time_makes_no_key() {
    let leader = Leader::founded().await;
    leader.days_later(24);
    leader.knows_the_time(false);
    let entries = leader.entries();
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(do_what_is_due(&leader).await, Vec::<String>::new());
    assert_eq!(leader.entries(), entries, "it logs nothing");
    leader.knows_the_time(true);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(state_of(&leader, 2), KeyState::Probed);
}

/// Server 2 made the key that the map names, and server 1 leads. Server 1 has no such key, so server 2 sends it.
#[tokio::test]
async fn an_identity_key_of_another_server_comes_in_when_the_map_names_it() {
    let mut leader = Leader::new().await;
    leader.name_a_new_identity().await;
    let made = leader.keys.step(Step::Identity, leader.now()).await;
    let made = to_vec(&Command::GroupKey(made.unwrap()));
    let mut not_named = Leader::new().await;
    let refused = identity_of_a_server(&not_named, &made).await;
    assert!(refused.is_err(), "the map of this group does not name it");
    not_named.name_a_new_identity().await;
    let refused = identity_of_a_server(&not_named, &made).await;
    assert!(refused.is_err(), "it names another one");
    identity_of_a_server(&leader, &made).await.unwrap();
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    leader.keys.open().await.unwrap();
}

#[tokio::test]
async fn another_server_sends_no_other_order_this_way() {
    let mut leader = Leader::new().await;
    leader.name_a_new_identity().await;
    look_after_keys(&leader, &leader.keys).await;
    let before = leader.entries();
    let retire = Command::GroupKey(KeyCmd::Retire {
        epoch: KeyEpoch::new(1),
    });
    let regular = Command::Tick(TickCmd {
        limit: PageLimit::MAX,
    });
    for order in [retire, regular] {
        assert!(identity_of_a_server(&leader, &to_vec(&order))
            .await
            .is_err());
    }
    assert_eq!(leader.entries(), before);
    leader.keys.open().await.unwrap();
}

/// Somebody asks to be let in as Anna, and nobody lets him in. After a week the storage forgets him.
#[tokio::test]
async fn what_is_due_is_done_once_and_a_quiet_cluster_logs_no_entry() {
    let leader = Leader::new().await;
    let quiet: Vec<String> = Vec::new();
    let entries = leader.entries();
    assert_eq!(do_what_is_due(&leader).await, quiet);
    assert_eq!(leader.entries(), entries);
    let mut base = Fixture::personal();
    let laptop = base.add_device(base.account, base.owner, DeviceState::Pending);
    let mut row = base.reg.device(&laptop).unwrap().unwrap();
    row.last_seen = DayStart::of(LeaderTime::from_secs(T0));
    let account = base.reg.account(&base.account).unwrap().unwrap();
    let member = base.reg.member(&base.account, &base.owner).unwrap();
    leader.commit(&[
        Change::PutAccount(account),
        Change::PutMember(member.unwrap()),
        Change::PutDevice(row),
    ]);
    leader.days_later(7);
    assert_eq!(do_what_is_due(&leader).await, quiet);
    assert_eq!(leader.entries(), entries, "this day is still his");
    leader.days_later(8);
    assert_eq!(do_what_is_due(&leader).await, quiet);
    assert_eq!(do_what_is_due(&leader).await, quiet);
    assert_eq!(leader.entries(), entries + 1);
    let row = look(&leader.sm, move |view| view.device(&laptop)).await;
    assert_eq!(row.unwrap().unwrap().state, DeviceState::Revoked);
}

/// Somebody has damaged a row of Anna's team log. The regular work goes on without her, and the operator reads whose log it is. It is
/// looked at again an hour later.
#[tokio::test]
async fn a_damaged_team_log_is_told_with_its_account() {
    let leader = Leader::new().await;
    let base = Fixture::personal();
    let account = base.reg.account(&base.account).unwrap().unwrap();
    let member = base.reg.member(&base.account, &base.owner).unwrap();
    leader.commit(&[
        Change::PutAccount(account),
        Change::PutMember(member.unwrap()),
        Change::PutLogMark(LogMark {
            account: base.account,
            log: LogOf::Team,
            run: Hash48::from_bytes([9; 48]),
            settled: LeaderTime::from_secs(T0),
            due: Some(LeaderTime::from_secs(T0 + 1)),
        }),
    ]);
    leader.days_later(1);
    let told = do_what_is_due(&leader).await;
    let whose = format!("the team log of {:?}", base.account);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told.iter().all(|line| line.contains(&whose)), "{told:?}");
    let entries = leader.entries();
    assert!(do_what_is_due(&leader).await.is_empty());
    assert_eq!(leader.entries(), entries, "it rests");
}
