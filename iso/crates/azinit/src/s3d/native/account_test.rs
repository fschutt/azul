use azlin_proto::control::INDEX_ALLOWANCE;
use azlin_regbase::DayStart;
use azlin_registry::rows::{AccountState, Holds};
use azlin_seams::Span;

use super::super::test_bed::{row, ALICE};
use super::*;

/// The first second of a day. The end of a ban is one too.
const NOW: u64 = 86_400 * 20_000;
const PLAN: u64 = 1 << 40;
const STORED: u64 = 700 << 20;

fn paid() -> AccountRow {
    AccountRow {
        quota: ByteCount::new(PLAN),
        ..row(&ALICE)
    }
}

fn in_state(state: AccountState) -> AccountRow {
    AccountRow { state, ..paid() }
}

fn held_for(why: ReadOnlyWhy) -> AccountRow {
    AccountRow {
        holds: Holds::empty().with(why).unwrap(),
        held: Some(ByteCount::new(STORED)),
        ..in_state(AccountState::ReadOnly)
    }
}

/// The days that are left before the account closes for everybody. 0: the last one is over.
fn banned(row: AccountRow, days: u32) -> AccountRow {
    let today = DayStart::of(LeaderTime::from_secs(NOW));
    let until = today.plus_days(Span::days(days)).unwrap();
    AccountRow {
        ban_until: Some(until),
        ..row
    }
}

fn account(row: &AccountRow) -> Account {
    let used = Used {
        own: STORED,
        beside: 0,
    };
    Account::of(
        row,
        ByteCount::new(STORED),
        used,
        LeaderTime::from_secs(NOW),
    )
}

/// The most bytes that the account may have, while nothing counts beside what its devices stored.
fn bytes(room: Result<Room, Refused>) -> Result<u64, Refused> {
    room.map(|room| room.line(0))
}

/// What a device may do in each state of its account. RED when a state is left out: a banned account that
/// still takes files, or an unpaid one whose owner cannot make room.
#[test]
fn what_an_account_may_do_in_each_state() {
    type Done = Result<(), Refused>;
    let ok: Done = Ok(());
    let shut: [Done; 4] = [(); 4].map(|()| Err(Refused::Shut));
    // it is read, and takes nothing
    let only_read: [Done; 4] = [
        Ok(()),
        Err(Refused::ReadOnly),
        Err(Refused::ReadOnly),
        Err(Refused::ReadOnly),
    ];
    let cases: Vec<(AccountRow, [Done; 4])> = vec![
        (paid(), [ok.clone(), ok.clone(), ok.clone(), ok.clone()]),
        (
            held_for(ReadOnlyWhy::Unpaid),
            [ok.clone(), Err(Refused::Unpaid), ok.clone(), ok.clone()],
        ),
        (
            held_for(ReadOnlyWhy::Operator),
            [ok.clone(), Err(Refused::ReadOnly), ok.clone(), ok.clone()],
        ),
        // its files are on their way to another place, and what is written now would stay behind. That ends by itself
        (
            held_for(ReadOnlyWhy::Moving),
            [
                ok.clone(),
                Err(Refused::NotNow),
                Err(Refused::NotNow),
                ok.clone(),
            ],
        ),
        (held_for(ReadOnlyWhy::LockdownPending), only_read.clone()),
        (held_for(ReadOnlyWhy::Closing), only_read.clone()),
        // a row that does not say why
        (in_state(AccountState::ReadOnly), only_read.clone()),
        (held_for(ReadOnlyWhy::Archived), shut.clone()),
        (in_state(AccountState::Archived), shut.clone()),
        (in_state(AccountState::Locked), shut.clone()),
        // its owner has asked for its end, and has some days to think again
        (in_state(AccountState::Deleting), only_read.clone()),
        (banned(paid(), 1), only_read.clone()),
        (banned(paid(), 0), shut.clone()),
        // two states at once: the stricter one counts
        (banned(held_for(ReadOnlyWhy::Unpaid), 1), only_read.clone()),
        (banned(held_for(ReadOnlyWhy::Archived), 1), shut),
        (
            AccountRow {
                state: AccountState::Deleting,
                ..held_for(ReadOnlyWhy::Unpaid)
            },
            only_read,
        ),
    ];
    for (row, [reads, files, index, deletes]) in cases {
        let account = account(&row);
        assert_eq!(account.may_read(), reads, "{row:?}");
        assert_eq!(account.room(Writes::Files).map(drop), files, "{row:?}");
        assert_eq!(account.room(Writes::Index).map(drop), index, "{row:?}");
        assert_eq!(account.may_delete(), deletes, "{row:?}");
    }
}

/// To delete a file on an encrypted drive is to write a new head. So an unpaid account writes its index, up
/// to a little more than it held, and no files. RED when it could go on up to its plan. An account that is paid
/// and full has the same little more, and its files do not.
#[test]
fn an_unpaid_account_writes_its_index_within_an_allowance() {
    let unpaid = account(&held_for(ReadOnlyWhy::Unpaid));
    assert_eq!(bytes(unpaid.room(Writes::Files)), Err(Refused::Unpaid));
    assert_eq!(
        bytes(unpaid.room(Writes::Index)),
        Ok(STORED + INDEX_ALLOWANCE)
    );
    // Nobody wrote down what it held. RED when that is "what it has now": the line then grows with every entry.
    let unknown = AccountRow {
        held: None,
        ..held_for(ReadOnlyWhy::Unpaid)
    };
    let unknown = account(&unknown);
    assert_eq!(bytes(unknown.room(Writes::Index)), Ok(INDEX_ALLOWANCE));
    let paid = account(&paid());
    assert_eq!(bytes(paid.room(Writes::Files)), Ok(PLAN));
    assert_eq!(bytes(paid.room(Writes::Index)), Ok(PLAN + INDEX_ALLOWANCE));
}

/// Somebody has 700 MiB and goes to a plan of 100 MiB. He stores no file more, and can still tidy up. RED when his index
/// ends at the smaller plan: he is over it for good then.
#[test]
fn an_account_over_a_smaller_plan_can_tidy_up() {
    let small = 100 << 20;
    let row = AccountRow {
        quota: ByteCount::new(small),
        held: Some(ByteCount::new(STORED)),
        ..paid()
    };
    let account = account(&row);
    assert_eq!(bytes(account.room(Writes::Files)), Ok(small));
    let index = account.room(Writes::Index).unwrap();
    assert_eq!(index.line(0), STORED + INDEX_ALLOWANCE);
    // what he hears is what he pays for
    assert_eq!(index.plan().get(), small);
    assert_eq!(account.may_delete(), Ok(()));
}
