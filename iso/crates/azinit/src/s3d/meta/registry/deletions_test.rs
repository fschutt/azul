//! Accounts that their owners have deleted go step by step, and none goes while the time is not certain.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use azlin_erasure::{Erased, Erasing, OncePart, Stage};
use azlin_proto::units::Millis;
use azlin_regbase::{AccountKind, AccountRole, DayStart, MemberId};
use azlin_registry::dispatch::Checks;
use azlin_registry::erase_rows::EraseRow;
use azlin_registry::rows::{AccountState, MemberState};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, RegistryRead, StoreError};

use super::super::issue::Signs;
use super::super::leader_tests::{Leader, DAY, T0};
use super::super::look::look;
use super::*;
use crate::s3d::raft::clock::testing::{keeper, wait_until_certain, Clock, World, NOON};
use crate::s3d::raft::clock::{Clocks, TimeKeeper};

const ANNA: AccountId = AccountId::from_bytes([0xa0; 16]);
const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);

/// What server 1 knows about the time. It votes alone.
struct OurClocks {
    time: Arc<TimeKeeper>,
    clock: Arc<Clock>,
    /// By so many minutes a permit is older when somebody wants to use it.
    minutes: AtomicU64,
    asked: AtomicUsize,
}

impl OurClocks {
    /// The clock is right, and so are three signed time servers. It is the time at which the leader of the test begins.
    async fn right() -> OurClocks {
        let world = World::at_noon();
        world.pass(Duration::from_secs(T0 - u64::try_from(NOON).unwrap()));
        let clock = world.clock(0);
        let time = keeper(1, &clock);
        time.begin(world);
        wait_until_certain(&time).await;
        OurClocks {
            time,
            clock,
            minutes: AtomicU64::new(0),
            asked: AtomicUsize::new(0),
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl AsksClocks for OurClocks {
    async fn permit(&self, kind: MassKind, up_to: LeaderTime) -> Permit {
        self.asked.fetch_add(1, Ordering::SeqCst);
        match self.time.permit(kind, &[BTreeSet::from([1])], up_to).await {
            Ok(permit) => Permit::Given(permit),
            Err(_) => Permit::Waits,
        }
    }

    fn steady(&self) -> SteadyTime {
        let later = Millis::new(self.minutes.load(Ordering::SeqCst) * 60_000);
        self.clock.moment().steady.later(later)
    }
}

/// An account with so many people.
fn account(account: AccountId, people: u16) -> Vec<Change> {
    let fixture = Fixture::new();
    let mut rows = vec![Change::PutAccount(
        fixture.account_row(account, AccountKind::Business),
    )];
    rows.extend((0..people).map(|number| {
        let mut id = *account.as_bytes();
        id[14..].copy_from_slice(&number.to_be_bytes());
        let id = MemberId::from_bytes(id);
        let row = fixture.member_row(account, id, AccountRole::Member, MemberState::Active);
        Change::PutMember(row)
    }));
    rows
}

/// The two rows of a deletion that has begun: the line that stays, and how far it is.
fn begun(account: AccountId) -> [Change; 2] {
    let line = Erased {
        account,
        paper: azlin_teamlog::EntitlementVersion(1),
        day: DayStart::of(LeaderTime::from_secs(T0)),
    };
    let under = Erasing {
        account,
        stage: Stage::Once(OncePart::FIRST),
    };
    [EraseRow::Line(line), EraseRow::Under(under)].map(Change::PutEraseRow)
}

/// Whether the group still has a row of Anna's account, and of Bob's.
async fn there(leader: &Leader) -> (bool, bool) {
    let rows = look(&leader.sm, |view| {
        Ok((
            view.account(&ANNA)?.is_some(),
            view.account(&BOB)?.is_some(),
        ))
    });
    rows.await.unwrap()
}

const QUIET: [String; 0] = [];

/// Anna's company with 1,200 people goes. Every step takes 500 rows at most, so others get their turn in between. Bob stays.
#[tokio::test]
async fn a_large_account_goes_in_steps_and_the_clocks_are_asked_once() {
    let leader = Leader::new().await;
    leader.commit(&account(ANNA, 1_200));
    leader.commit(&begun(ANNA));
    leader.commit(&account(BOB, 1));
    let clocks = OurClocks::right().await;
    let before = leader.entries();
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert_eq!(there(&leader).await, (false, true));
    let steps = leader.entries() - before;
    assert!((3..=64).contains(&steps), "{steps} steps");
    assert_eq!(clocks.asked(), 1);
    // It is done: from now on nobody is asked, and no entry is written.
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert_eq!(leader.entries(), before + steps);
    assert_eq!(clocks.asked(), 1);
}

/// Somebody sets the clock of the leader a day ahead. No step is written until it is right again.
#[tokio::test]
async fn while_the_time_is_not_certain_no_account_goes() {
    let leader = Leader::new().await;
    leader.commit(&account(ANNA, 3));
    leader.commit(&begun(ANNA));
    let clocks = OurClocks::right().await;
    let before = leader.entries();
    clocks.clock.set_ahead(i64::try_from(DAY).unwrap());
    leader.days_later(1);
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert_eq!((leader.entries(), clocks.asked()), (before, 1));
    assert!(there(&leader).await.0);
    clocks.clock.set_ahead(0);
    leader.days_later(0);
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert!(!there(&leader).await.0);
}

/// The leader was busy for eleven minutes after it had asked the clocks. The next look asks them again.
#[tokio::test]
async fn a_permit_that_is_too_old_writes_no_step() {
    let leader = Leader::new().await;
    leader.commit(&account(ANNA, 3));
    leader.commit(&begun(ANNA));
    let clocks = OurClocks::right().await;
    let before = leader.entries();
    clocks.minutes.store(11, Ordering::SeqCst);
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert_eq!(leader.entries(), before);
    clocks.minutes.store(0, Ordering::SeqCst);
    assert_eq!(go_on(&leader, &clocks).await, QUIET);
    assert!(!there(&leader).await.0);
}

/// Anna's deletion is under way, and the line that has to stay of it is missing. An operator hears of it. Bob's account goes.
#[tokio::test]
async fn rows_that_contradict_each_other_hold_up_only_their_account() {
    let leader = Leader::new().await;
    for one in [ANNA, BOB] {
        leader.commit(&account(one, 3));
    }
    let [_line, under] = begun(ANNA);
    leader.commit(&[under]);
    leader.commit(&begun(BOB));
    let told = go_on(&leader, &OurClocks::right().await).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(&format!("{ANNA:?}")), "{told:?}");
    assert_eq!(there(&leader).await, (true, false));
}

/// The row of the account says that its fourteen days are over, and there is no team log with an order in it. It stays, and an operator
/// hears of it.
#[tokio::test]
async fn without_the_order_in_the_team_log_no_account_goes() {
    let leader = Leader::new().await;
    let mut row = Fixture::new().account_row(ANNA, AccountKind::Personal);
    row.state = AccountState::Deleting;
    row.step_due = Some(DayStart::of(LeaderTime::from_secs(T0)));
    leader.commit(&[Change::PutAccount(row)]);
    let clocks = OurClocks::right().await;
    let before = leader.entries();
    let told = go_on(&leader, &clocks).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(&format!("{ANNA:?}")), "{told:?}");
    assert_eq!((leader.entries(), clocks.asked()), (before, 0));
    assert!(there(&leader).await.0);
}

/// A leader who gets this answer to each step for Anna's account.
struct NotForAnna<'a> {
    leader: &'a Leader,
    why: NodeError,
    asked: AtomicUsize,
}

impl Leads for NotForAnna<'_> {
    fn signs(&self) -> &dyn Signs {
        self.leader.signs()
    }

    fn now(&self) -> Result<LeaderTime, NodeError> {
        Leads::now(self.leader)
    }

    async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        self.leader.look_with(rows).await
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        if order.account() != Some(ANNA) {
            return self.leader.log(order).await;
        }
        self.asked.fetch_add(1, Ordering::SeqCst);
        Err(match &self.why {
            NodeError::Unavailable(why) => NodeError::Unavailable(why.clone()),
            other => NodeError::Internal(other.to_string()),
        })
    }
}

/// A row of Anna's account is damaged, so the leader's trial refuses each step for it. RED when Bob's account waits for hers, and when
/// nobody hears of it.
#[tokio::test]
async fn a_step_that_the_group_refuses_holds_up_only_its_account() {
    let leader = Leader::new().await;
    for one in [ANNA, BOB] {
        leader.commit(&account(one, 3));
        leader.commit(&begun(one));
    }
    let clocks = OurClocks::right().await;
    let refused = NotForAnna {
        leader: &leader,
        why: NodeError::Internal("the metadata cannot take this request".into()),
        asked: AtomicUsize::new(0),
    };
    let told = go_on(&refused, &clocks).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(&format!("{ANNA:?}")), "{told:?}");
    assert_eq!(there(&leader).await, (true, false));
    assert_eq!(refused.asked.load(Ordering::SeqCst), 1, "once in a look");
}

/// Most servers of the group are away. Every further step would wait for them again, and it is no fault of an account.
#[tokio::test]
async fn without_a_majority_the_look_ends_at_the_first_step() {
    let leader = Leader::new().await;
    for one in [ANNA, BOB] {
        leader.commit(&account(one, 3));
        leader.commit(&begun(one));
    }
    let clocks = OurClocks::right().await;
    let before = leader.entries();
    let away = NotForAnna {
        leader: &leader,
        why: NodeError::Unavailable("no majority".into()),
        asked: AtomicUsize::new(0),
    };
    assert_eq!(go_on(&away, &clocks).await, QUIET);
    assert_eq!(away.asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        (there(&leader).await, leader.entries()),
        ((true, true), before)
    );
}
