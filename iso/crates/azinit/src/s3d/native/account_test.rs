use azlin_proto::raft::StoredBytes;
use azlin_proto::units::Days;

use super::*;

const NOW: u64 = 1_790_000_000;
const QUOTA: u64 = 1 << 40;

const HERE: Around = Around {
    home: Home::Here,
    moves: Move::No,
    frozen_at: None,
};

fn row() -> Row {
    Row {
        name: "ac".repeat(16),
        block_id: 1,
        quota_bytes: ByteSize::new(QUOTA),
        read_only: false,
        canary: false,
        created_at: 0,
        deleted_at: None,
        retention_days: Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::default(),
    }
}

fn read_only(why: ReadOnlyWhy) -> Row {
    Row {
        read_only: true,
        read_only_reason: why,
        ..row()
    }
}

fn account(row: &Row, around: Around) -> Account {
    Account::of(row, around, LeaderTime::from_secs(NOW))
}

fn bytes(quota: Result<QuotaCheck, Refused>) -> Result<u64, Refused> {
    quota.map(|quota| match quota {
        QuotaCheck::Enforce(StoredBytes(most)) => most,
        exempt => panic!("{exempt:?}"),
    })
}

/// What a device may do in each state of its account. RED when a state is left out: a banned account that
/// still takes files, or an unpaid one whose owner cannot make room.
#[test]
fn what_an_account_may_do_in_each_state() {
    type Done = Result<(), Refused>;
    let ok: Done = Ok(());
    let cases: Vec<(Row, [Done; 3])> = vec![
        (row(), [ok.clone(), ok.clone(), ok.clone()]),
        (
            read_only(ReadOnlyWhy::Unpaid),
            [ok.clone(), Err(Refused::Unpaid), ok.clone()],
        ),
        (
            read_only(ReadOnlyWhy::Operator),
            [ok.clone(), Err(Refused::ReadOnly), ok.clone()],
        ),
        (
            read_only(ReadOnlyWhy::LockdownPending),
            [
                ok.clone(),
                Err(Refused::ReadOnly),
                Err(Refused::ReadOnly),
            ],
        ),
        (
            read_only(ReadOnlyWhy::Closing),
            [
                ok.clone(),
                Err(Refused::ReadOnly),
                Err(Refused::ReadOnly),
            ],
        ),
        (
            read_only(ReadOnlyWhy::Unknown),
            [
                ok.clone(),
                Err(Refused::ReadOnly),
                Err(Refused::ReadOnly),
            ],
        ),
        (
            read_only(ReadOnlyWhy::Archived),
            [Err(Refused::Shut), Err(Refused::Shut), Err(Refused::Shut)],
        ),
        (
            Row {
                ban_until: Some(NOW as i64 + 1),
                ..row()
            },
            [
                ok.clone(),
                Err(Refused::ReadOnly),
                Err(Refused::ReadOnly),
            ],
        ),
        // the second in which the ban's grace ends belongs to the time after
        (
            Row {
                ban_until: Some(NOW as i64),
                ..row()
            },
            [Err(Refused::Shut), Err(Refused::Shut), Err(Refused::Shut)],
        ),
        // two states at once: each may refuse
        (
            Row {
                ban_until: Some(NOW as i64 + 1),
                ..read_only(ReadOnlyWhy::Archived)
            },
            [
                Err(Refused::Shut),
                Err(Refused::ReadOnly),
                Err(Refused::ReadOnly),
            ],
        ),
    ];
    for (row, [reads, writes, deletes]) in cases {
        let account = account(&row, HERE);
        assert_eq!(account.may_read(), reads, "{row:?}");
        assert_eq!(account.room(Writes::Files).map(drop), writes, "{row:?}");
        assert_eq!(account.may_delete(), deletes, "{row:?}");
    }
}

/// An account whose files are being moved takes no write, because it would stay behind. Its copy at the old
/// place is read and nothing else.
#[test]
fn an_account_that_moves_takes_no_writes() {
    let moving = Around {
        moves: Move::Runs,
        ..HERE
    };
    let account_moving = account(&row(), moving);
    assert_eq!(account_moving.may_read(), Ok(()));
    assert_eq!(account_moving.room(Writes::Index), Err(Refused::NotNow));
    assert_eq!(account_moving.may_delete(), Ok(()));
    // an unpaid account still writes its index, and not while it moves
    let unpaid = account(
        &read_only(ReadOnlyWhy::Unpaid),
        Around {
            frozen_at: Some(5),
            ..moving
        },
    );
    assert_eq!(unpaid.room(Writes::Index), Err(Refused::NotNow));
    let left = account(
        &row(),
        Around {
            home: Home::Elsewhere,
            ..HERE
        },
    );
    assert_eq!(left.may_read(), Ok(()));
    assert_eq!(left.room(Writes::Files), Err(Refused::Busy));
    assert_eq!(left.may_delete(), Err(Refused::Busy));
}

/// To delete a file on an encrypted drive is to write a new head. So an unpaid account writes its index, up
/// to a little more than it held, and no files. RED when it could go on up to its quota.
#[test]
fn an_unpaid_account_writes_its_index_within_an_allowance() {
    use azlin_proto::control::INDEX_ALLOWANCE;
    let held = 700 << 20;
    let frozen = Around {
        frozen_at: Some(held),
        ..HERE
    };
    let unpaid = account(&read_only(ReadOnlyWhy::Unpaid), frozen);
    assert_eq!(bytes(unpaid.room(Writes::Files)), Err(Refused::Unpaid));
    assert_eq!(
        bytes(unpaid.room(Writes::Index)),
        Ok(held + INDEX_ALLOWANCE)
    );
    // what it held is not written down yet, so nobody knows where the allowance begins
    let unknown = account(&read_only(ReadOnlyWhy::Unpaid), HERE);
    assert_eq!(bytes(unknown.room(Writes::Index)), Err(Refused::Unpaid));
    // a paid one has its quota for both
    for writes in [Writes::Files, Writes::Index] {
        assert_eq!(bytes(account(&row(), frozen).room(writes)), Ok(QUOTA));
    }
}

/// After somebody used the recovery code nobody deletes for a while, and the device hears until when.
#[test]
fn a_pause_for_deletes_has_an_end() {
    let pause = |until| {
        let row = Row {
            lockdown_until: Some(until),
            ..row()
        };
        account(&row, HERE).deletes_from()
    };
    let now = NOW as i64;
    assert_eq!(pause(now + 60), Some(LeaderTime::from_secs(NOW + 60)));
    assert_eq!(pause(now), None);
    assert_eq!(pause(now - 1), None);
    assert_eq!(account(&row(), HERE).deletes_from(), None);
}
