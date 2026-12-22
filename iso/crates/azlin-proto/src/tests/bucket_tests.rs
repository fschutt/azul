//! The bucket mirror's steps (ARCH29 9.12.2 B1, 9.12.5; unit U3b): the wire form, the MAC of an outbox row and its judgement, what a step does to a bucket row, and what a
//! step that loosens or destroys is re-checked against.

use super::*;
use crate::control::ReadOnlyWhy;

fn at(t: i64) -> UnixSecs<WorkerClock> {
    UnixSecs::new(t)
}
fn db(t: i64) -> UnixSecs<DbClock> {
    UnixSecs::new(t)
}
fn master(gen: u32, fill: u8) -> MasterKey {
    MasterKey::new(gen, [fill; 32])
}

const ALL: [Step; 11] = [
    Step::Hold(Why::Unpaid),
    Step::Hold(Why::Archived),
    Step::Hold(Why::LockdownPending),
    Step::Lift(Why::Unpaid),
    Step::Lift(Why::Archived),
    Step::Lift(Why::LockdownPending),
    Step::Unban {
        until: UnixSecs::new(5),
    },
    Step::Delete {
        at: UnixSecs::new(6),
    },
    Step::LockdownUntil(UnixSecs::new(7)),
    Step::Revoke {
        at: UnixSecs::new(8),
    },
    Step::Quota,
];

/// Every step is its row's two columns and back; a name this build does not know, an argument a kind does not have and one it lacks are no step (4PD3-6: the bound per kind).
#[test]
fn arch31_4p_a_step_is_its_two_columns_and_nothing_else_is_a_step() {
    for step in ALL.iter().chain([&Step::LockDue { until: at(9) }]) {
        let (name, arg) = step.wire();
        assert_eq!(Step::from_wire(&name, arg), Some(*step), "{name}");
    }
    assert_eq!(
        Step::from_wire("hold_unpaid", Some(1)),
        None,
        "a hold has no argument"
    );
    assert_eq!(
        Step::from_wire("quota", Some(1)),
        None,
        "the quota is derived, never carried"
    );
    assert_eq!(
        Step::from_wire("unban", None),
        None,
        "an unban without the end it lifts"
    );
    assert_eq!(Step::from_wire("delete", None), None);
    assert_eq!(
        Step::from_wire("lift_operator", None),
        None,
        "an operator's freeze is no step"
    );
    assert_eq!(
        Step::from_wire("hold_moving", None),
        None,
        "nor is a bucket move's hold"
    );
    assert_eq!(Step::from_wire("hold_", None), None);
    assert_eq!(Step::from_wire("", None), None);
    assert_eq!(Step::from_wire("frobnicate", Some(1)), None);
}

/// The classes the flush reads: a timer is no bucket step, `Lift`, `Unban` and `Quota` loosen (4PD3-8: `Quota` included), `Delete` and `Revoke` cannot be taken back.
#[test]
fn arch31_4p_the_steps_are_classed_by_what_they_may_do() {
    assert!(Step::LockDue { until: at(1) }.is_timer());
    assert!(ALL.iter().all(|s| !s.is_timer()));
    let loosening: Vec<&Step> = ALL.iter().filter(|s| s.loosens()).collect();
    assert_eq!(
        loosening,
        [
            &Step::Lift(Why::Unpaid),
            &Step::Lift(Why::Archived),
            &Step::Lift(Why::LockdownPending),
            &Step::Unban { until: at(5) },
            &Step::Quota
        ]
    );
    let destroying: Vec<&Step> = ALL.iter().filter(|s| s.destroys()).collect();
    assert_eq!(
        destroying,
        [&Step::Delete { at: at(6) }, &Step::Revoke { at: at(8) }]
    );
}

fn row(step: Step, master: &MasterKey, since: i64) -> Row {
    Row {
        id: 1,
        drive: "d_x".into(),
        step,
        since: db(since),
        nonce: "n0".into(),
        mac: sign(master, "d_x", &step, "n0", db(since)),
        tries: 0,
    }
}

/// A row is genuine under a held generation, and a change of any field it covers - the drive, the step, its argument, the nonce, the time - or another key makes it forged: a writer of
/// `accounts` can neither make a row nor steer one (4PD2-2).
#[test]
fn arch31_4p_an_outbox_row_is_genuine_only_as_signed() {
    let m = master(1, 7);
    let held = [m.clone()];
    let now = db(1_000_000);
    for step in ALL {
        assert_eq!(
            row(step, &m, 999_000).judge(&held, now),
            Judged::Genuine,
            "{step:?}"
        );
    }
    let base = row(Step::Delete { at: at(50) }, &m, 999_000);
    let forged = [
        Row {
            drive: "d_y".into(),
            ..base.clone()
        },
        Row {
            step: Step::Delete { at: at(51) },
            ..base.clone()
        },
        Row {
            step: Step::Hold(Why::Unpaid),
            ..base.clone()
        },
        Row {
            nonce: "n1".into(),
            ..base.clone()
        },
        Row {
            since: db(999_001),
            ..base.clone()
        },
        Row {
            mac: String::new(),
            ..base.clone()
        },
    ];
    for r in forged {
        assert_eq!(r.judge(&held, now), Judged::Forged, "{r:?}");
    }
    let other_key = row(Step::Delete { at: at(50) }, &master(1, 9), 999_000);
    assert_eq!(
        other_key.judge(&held, now),
        Judged::Forged,
        "a key nobody holds"
    );
    // a generation that is retired is not held: its rows are forged to this server
    assert_eq!(base.judge(&[master(2, 8)], now), Judged::Forged);
}

/// The MAC binds the time, so an old row is a replay and one from the future is a forger's: older than seven days is stale, ahead of the clock by more than ten minutes is refused, a clock a
/// little ahead is no reason to refuse (4PD2-2).
#[test]
fn arch31_4p_an_old_row_is_stale_and_one_from_the_future_is_refused() {
    let m = master(1, 7);
    let held = [m.clone()];
    let now = db(10_000_000);
    let step = Step::Hold(Why::Unpaid);
    assert_eq!(
        row(step, &m, 10_000_000 - 7 * 86_400).judge(&held, now),
        Judged::Genuine,
        "exactly seven days"
    );
    assert_eq!(
        row(step, &m, 10_000_000 - 7 * 86_400 - 1).judge(&held, now),
        Judged::Stale
    );
    assert_eq!(
        row(step, &m, 10_000_000 + 600).judge(&held, now),
        Judged::Genuine,
        "ten minutes ahead"
    );
    assert_eq!(
        row(step, &m, 10_000_000 + 601).judge(&held, now),
        Judged::FromTheFuture
    );
    // a stale row is also checked for its MAC first: a forged old row is forged, not stale
    let forged = Row {
        mac: "x".into(),
        ..row(step, &m, 1)
    };
    assert_eq!(forged.judge(&held, now), Judged::Forged);
}

fn bucket() -> Bucket {
    Bucket {
        name: "d-x".into(),
        block_id: 1,
        quota_bytes: ByteSize::gib(1),
        read_only: false,
        canary: false,
        created_at: 1,
        deleted_at: None,
        retention_days: crate::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::Unpaid,
    }
}

/// A hold is set once and lifted once, every other hold stays, and a repeat changes nothing: the flush of a repeated or raced row converges (every step is idempotent).
#[test]
fn arch31_4p_holds_are_set_and_lifted_one_reason_at_a_time_and_repeats_change_nothing() {
    let (mut b, mut h) = (bucket(), Holds::default());
    assert!(apply(&Step::Hold(Why::Unpaid), &mut b, &mut h, None).changed);
    assert!(
        !apply(&Step::Hold(Why::Unpaid), &mut b, &mut h, None).changed,
        "twice"
    );
    assert!(apply(&Step::Hold(Why::Archived), &mut b, &mut h, None).changed);
    assert!(apply(&Step::Lift(Why::Unpaid), &mut b, &mut h, None).changed);
    assert!(
        h.has(ReadOnlyWhy::Archived),
        "the lock stays when the unpaid hold goes"
    );
    assert!(!h.has(ReadOnlyWhy::Unpaid));
    assert!(
        !apply(&Step::Lift(Why::Unpaid), &mut b, &mut h, None).changed,
        "twice"
    );
    h.hold(ReadOnlyWhy::Operator);
    apply(&Step::Lift(Why::Archived), &mut b, &mut h, None);
    assert_eq!(
        h.effective(),
        Some(ReadOnlyWhy::Operator),
        "an operator's freeze is no step's to lift"
    );
}

/// `Unban{until}` lifts the ban ONLY if it is still `until`, and takes the deletion back ONLY if it is `until` (4PD3-7): a newer explicit ban's ctl step is not undone, and an
/// operator's own `deleted_at` is not taken back.
#[test]
fn arch31_4p_an_unban_lifts_only_the_ban_and_the_deletion_it_names() {
    let unban = Step::Unban { until: at(500) };
    let mut b = bucket();
    b.ban_until = Some(500);
    b.deleted_at = Some(500);
    assert!(apply(&unban, &mut b, &mut Holds::default(), None).changed);
    assert_eq!((b.ban_until, b.deleted_at), (None, None));
    let mut newer = bucket();
    newer.ban_until = Some(900);
    newer.deleted_at = Some(700);
    assert!(!apply(&unban, &mut newer, &mut Holds::default(), None).changed);
    assert_eq!(
        (newer.ban_until, newer.deleted_at),
        (Some(900), Some(700)),
        "a newer ban and an operator's deletion stay"
    );
}

/// `Delete` marks a bucket that is not deleted and never moves a deletion that is; a lockdown never shortens an earlier one; the quota is the one the caller derived and none
/// when it derived none; `Revoke` is not the bucket row's and says so; a timer does nothing.
#[test]
fn arch31_4p_delete_lockdown_quota_revoke_and_the_timer() {
    let mut b = bucket();
    let mut h = Holds::default();
    assert!(apply(&Step::Delete { at: at(100) }, &mut b, &mut h, None).changed);
    assert!(!apply(&Step::Delete { at: at(200) }, &mut b, &mut h, None).changed);
    assert_eq!(b.deleted_at, Some(100), "never moved");
    assert!(apply(&Step::LockdownUntil(at(300)), &mut b, &mut h, None).changed);
    assert!(!apply(&Step::LockdownUntil(at(250)), &mut b, &mut h, None).changed);
    assert_eq!(b.lockdown_until, Some(300), "never shortened");
    assert!(apply(&Step::LockdownUntil(at(400)), &mut b, &mut h, None).changed);
    assert_eq!(b.lockdown_until, Some(400));
    assert!(
        !apply(&Step::Quota, &mut b, &mut h, None).changed,
        "no quota derived: none written"
    );
    assert!(apply(&Step::Quota, &mut b, &mut h, Some(ByteSize::gib(5))).changed);
    assert_eq!(b.quota_bytes, ByteSize::gib(5));
    let before = b.clone();
    let revoked = apply(&Step::Revoke { at: at(77) }, &mut b, &mut h, None);
    assert_eq!((revoked.changed, revoked.revoke), (false, Some(at(77))));
    assert!(!apply(&Step::LockDue { until: at(1) }, &mut b, &mut h, None).changed);
    assert_eq!(b, before, "neither changed the row");
}

fn facts<'a>(
    status: &'a str,
    paid: Option<i64>,
    ban: Option<(i64, bool)>,
    lockdown: bool,
) -> Facts<'a> {
    Facts {
        status,
        paid_until: paid.map(at),
        ban: ban.map(|(until, locked)| Ban {
            until: at(until),
            locked,
        }),
        lockdown_pending: lockdown,
        now: at(1_000),
    }
}

/// A replayed restrict cannot hold a paid drive, a replayed lift cannot lift a hold the drive has again, and a deletion needs the locked ban of its own end or a retired drive (4PD3-8, 4PD2-2).
#[test]
fn arch31_4p_a_step_is_applied_only_while_what_justified_it_stands() {
    let paid = facts("active", Some(2_000), None, false);
    let lapsed = facts("active", Some(500), None, false);
    let read_only = facts("read_only", Some(500), None, false);
    let archived = facts("archived", Some(500), None, false);
    let restoring = facts("restore_pending", Some(500), None, false);
    // Hold(Unpaid): only a read-only or lapsed drive
    assert!(
        recheck(&Step::Hold(Why::Unpaid), &paid).is_err(),
        "a replayed hold cannot hold a paid drive"
    );
    assert!(recheck(&Step::Hold(Why::Unpaid), &lapsed).is_ok());
    assert!(recheck(&Step::Hold(Why::Unpaid), &read_only).is_ok());
    assert!(
        recheck(
            &Step::Hold(Why::Unpaid),
            &facts("active", None, None, false)
        )
        .is_ok(),
        "no period at all is lapsed"
    );
    // Lift(Unpaid): only an active drive with its period ahead
    assert!(recheck(&Step::Lift(Why::Unpaid), &paid).is_ok());
    assert!(recheck(&Step::Lift(Why::Unpaid), &lapsed).is_err());
    assert!(recheck(&Step::Lift(Why::Unpaid), &read_only).is_err());
    assert!(recheck(&Step::Lift(Why::Unpaid), &archived).is_err());
    // the lock
    assert!(recheck(&Step::Hold(Why::Archived), &archived).is_ok());
    assert!(recheck(&Step::Hold(Why::Archived), &restoring).is_ok());
    assert!(recheck(&Step::Hold(Why::Archived), &paid).is_err());
    assert!(recheck(&Step::Lift(Why::Archived), &paid).is_ok());
    assert!(recheck(&Step::Lift(Why::Archived), &archived).is_err());
    assert!(recheck(&Step::Lift(Why::Archived), &restoring).is_err());
    // the lockdown notice
    let noticed = facts("active", Some(2_000), None, true);
    assert!(recheck(&Step::Hold(Why::LockdownPending), &noticed).is_ok());
    assert!(recheck(&Step::Hold(Why::LockdownPending), &paid).is_err());
    assert!(recheck(&Step::Lift(Why::LockdownPending), &paid).is_ok());
    assert!(recheck(&Step::Lift(Why::LockdownPending), &noticed).is_err());
    // Unban: only a drive without a ban
    let banned = facts("active", Some(2_000), Some((500, true)), false);
    assert!(recheck(&Step::Unban { until: at(500) }, &paid).is_ok());
    assert!(
        recheck(&Step::Unban { until: at(500) }, &banned).is_err(),
        "banned again"
    );
    // Delete: the verified ban of THIS end and locked, or a retired drive
    assert!(recheck(&Step::Delete { at: at(500) }, &banned).is_ok());
    assert!(
        recheck(&Step::Delete { at: at(501) }, &banned).is_err(),
        "another end"
    );
    assert!(
        recheck(
            &Step::Delete { at: at(500) },
            &facts("active", Some(2_000), Some((500, false)), false)
        )
        .is_err(),
        "the ban is not locked"
    );
    assert!(recheck(&Step::Delete { at: at(500) }, &paid).is_err());
    assert!(recheck(
        &Step::Delete { at: at(500) },
        &facts("retired", None, None, false)
    )
    .is_ok());
    // Revoke: a ban that has ended by then, or a time that is not ahead (a lockdown's finish)
    assert!(recheck(&Step::Revoke { at: at(600) }, &banned).is_ok());
    assert!(
        recheck(&Step::Revoke { at: at(400) }, &banned).is_ok(),
        "now is 1000: not ahead"
    );
    assert!(
        recheck(&Step::Revoke { at: at(5_000) }, &paid).is_err(),
        "in the future, no ban"
    );
    assert!(
        recheck(&Step::Revoke { at: at(5_000) }, &banned).is_ok(),
        "the ban ended before it"
    );
    // the quota is derived and a lockdown pause only restricts: no justification to lose
    assert!(recheck(&Step::Quota, &paid).is_ok());
    assert!(recheck(&Step::LockdownUntil(at(9)), &paid).is_ok());
}

/// The argument is bounded PER KIND (4PD3-6): a lockdown's delete pause is days ahead by design and passes up to the pause plus the skew, a deletion, a revocation or an unban may be at most the
/// skew ahead, and the kinds without an argument and the timer have no bound.
#[test]
fn arch31_4p_an_argument_is_bounded_per_kind() {
    let now = at(1_000_000);
    let pause = Secs::new(3 * 86_400);
    let ok = |s: Step| s.within(now, pause);
    assert!(
        ok(Step::LockdownUntil(at(1_000_000 + 3 * 86_400 + 600))),
        "the pause and the skew"
    );
    assert!(!ok(Step::LockdownUntil(at(1_000_000 + 3 * 86_400 + 601))));
    assert!(
        ok(Step::LockdownUntil(at(5))),
        "a time behind is not a lie about the future"
    );
    for far in [
        Step::Delete { at: at(1_000_601) },
        Step::Revoke { at: at(1_000_601) },
        Step::Unban {
            until: at(1_000_601),
        },
    ] {
        assert!(!ok(far), "{far:?}: more than the skew ahead");
    }
    for near in [
        Step::Delete { at: at(1_000_600) },
        Step::Revoke { at: at(1_000_000) },
        Step::Unban { until: at(900_000) },
    ] {
        assert!(ok(near), "{near:?}");
    }
    for free in [
        Step::Hold(Why::Unpaid),
        Step::Lift(Why::Archived),
        Step::Quota,
        Step::LockDue {
            until: at(1_000_000 + 99 * 86_400),
        },
    ] {
        assert!(ok(free), "{free:?}");
    }
}

fn pending(id: i64, step: Step, m: &MasterKey, since: i64) -> Row {
    Row {
        id,
        ..row(step, m, since)
    }
}

/// The flush at 1,000,000 on both clocks: `f` is judged as of then.
fn plan_at(rows: &[Row], held: &[MasterKey], f: &Facts<'_>) -> Plan {
    plan(
        rows,
        held,
        db(1_000_000),
        Secs::new(3 * 86_400),
        &Facts {
            now: at(1_000_000),
            ..*f
        },
    )
}

/// A flush sorts its rows: the genuine and justified are applied in `id` order (a later row never before an earlier one), a forged, stale, from-the-future or out-of-bound row is quarantined, a row whose
/// justification is gone is refused (deleted with an event), a timer and a row already quarantined are left alone (4PD2-2, 4PD3-6, 4PD3-8, 4PD3B-4).
#[test]
fn arch31_4p_a_flush_sorts_its_rows_into_apply_quarantine_refuse_and_skip() {
    let m = master(1, 7);
    let held = [m.clone()];
    let paid = facts("active", Some(2_000_000), None, false);
    let lapsed_drive = facts("active", Some(500_000), None, false);
    let rows = vec![
        pending(9, Step::Lift(Why::Unpaid), &m, 999_000),
        pending(3, Step::Hold(Why::Unpaid), &m, 999_000),
        pending(5, Step::Delete { at: at(1_000_600) }, &m, 999_000),
        pending(7, Step::Hold(Why::Archived), &master(1, 9), 999_000),
        pending(4, Step::Hold(Why::Unpaid), &m, 1_000_000 - 8 * 86_400),
        pending(6, Step::Hold(Why::Unpaid), &m, 1_000_000 + 700),
        pending(
            8,
            Step::LockDue {
                until: at(1_000_000),
            },
            &m,
            999_000,
        ),
        Row {
            tries: QUARANTINE,
            ..pending(2, Step::Quota, &m, 999_000)
        },
    ];
    // a paid drive: the lift is justified, the hold is a replay, the deletion has no locked ban
    let p = plan_at(&rows, &held, &paid);
    assert_eq!(
        p.apply.iter().map(|r| r.id).collect::<Vec<_>>(),
        [9],
        "only the lift of a paid drive"
    );
    assert_eq!(p.skipped, 2, "the timer and the quarantined row");
    let refused: Vec<(i64, &Cause)> = p.refuse.iter().map(|(r, c)| (r.id, c)).collect();
    assert!(
        refused
            .iter()
            .any(|(id, c)| *id == 3 && matches!(c, Cause::Unjustified(_))),
        "a replayed hold on a paid drive: {refused:?}"
    );
    assert!(
        refused
            .iter()
            .any(|(id, c)| *id == 5 && matches!(c, Cause::Unjustified(_))),
        "a deletion without a locked ban: {refused:?}"
    );
    let quarantined: Vec<(i64, &Cause)> = p.quarantine.iter().map(|(r, c)| (r.id, c)).collect();
    assert!(
        quarantined.contains(&(7, &Cause::Judged(Judged::Forged))),
        "{quarantined:?}"
    );
    assert!(quarantined.contains(&(4, &Cause::Judged(Judged::Stale))));
    assert!(quarantined.contains(&(6, &Cause::Judged(Judged::FromTheFuture))));
    // the same rows against a lapsed drive: the hold is justified (and comes first by id), the lift is not
    let p = plan_at(&rows, &held, &lapsed_drive);
    assert_eq!(
        p.apply.iter().map(|r| r.id).collect::<Vec<_>>(),
        [3],
        "the hold of a lapsed drive"
    );
    assert!(
        p.refuse.iter().any(|(r, _)| r.id == 9),
        "the lift of a lapsed drive is refused"
    );
}

/// A row out of its kind's bound is quarantined, not refused (4PD3-6): `LockdownUntil` may be days ahead, a deletion may not.
#[test]
fn arch31_4p_an_argument_out_of_bound_is_quarantined() {
    let m = master(1, 7);
    let held = [m.clone()];
    let f = facts("active", Some(2_000_000), None, false);
    let rows = vec![
        pending(
            1,
            Step::LockdownUntil(at(1_000_000 + 2 * 86_400)),
            &m,
            999_000,
        ),
        pending(
            2,
            Step::Delete {
                at: at(1_000_000 + 86_400),
            },
            &m,
            999_000,
        ),
        pending(
            3,
            Step::LockdownUntil(at(1_000_000 + 4 * 86_400)),
            &m,
            999_000,
        ),
    ];
    let p = plan_at(&rows, &held, &f);
    assert_eq!(
        p.apply.iter().map(|r| r.id).collect::<Vec<_>>(),
        [1],
        "the pause is days ahead by design"
    );
    assert_eq!(
        p.quarantine
            .iter()
            .map(|(r, c)| (r.id, c.clone()))
            .collect::<Vec<_>>(),
        [(2, Cause::Unbounded), (3, Cause::Unbounded)]
    );
    assert!(p.refuse.is_empty());
}

/// The rows of a plan are ONE combined change (B1 rule 4): an `end_notice` lifts the pending lockdown, holds unpaid while the drive is unpaid and sets the delete pause in one row; a repeated flush
/// changes nothing; the revocations are collected for the builders.
#[test]
fn arch31_4p_the_rows_of_a_plan_are_one_combined_change_and_a_repeat_changes_nothing() {
    let m = master(1, 7);
    let held = [m.clone()];
    let f = facts("read_only", Some(500_000), None, false);
    let rows = vec![
        pending(1, Step::Lift(Why::LockdownPending), &m, 999_000),
        pending(2, Step::Hold(Why::Unpaid), &m, 999_000),
        pending(3, Step::LockdownUntil(at(1_100_000)), &m, 999_000),
        pending(4, Step::Revoke { at: at(1_000_000) }, &m, 999_000),
    ];
    let p = plan_at(&rows, &held, &f);
    assert_eq!(p.apply.len(), 4, "{p:?}");
    let (mut b, mut h) = (bucket(), Holds::default());
    h.hold(ReadOnlyWhy::LockdownPending);
    let once = apply_plan(&p, &mut b, &mut h, None);
    assert!(once.changed);
    assert_eq!(once.revokes, [at(1_000_000)]);
    assert!(h.has(ReadOnlyWhy::Unpaid) && !h.has(ReadOnlyWhy::LockdownPending));
    assert_eq!(b.lockdown_until, Some(1_100_000));
    let again = apply_plan(&p, &mut b, &mut h, None);
    assert!(!again.changed, "a repeated or raced flush converges");
    assert_eq!(
        again.revokes,
        [at(1_000_000)],
        "the revocation rows are idempotent in their own table"
    );
}

fn census<'a>(f: Facts<'a>, lockdown: Option<i64>, pending: bool, lock_due: bool) -> Census<'a> {
    Census {
        facts: Facts {
            now: at(1_000_000),
            ..f
        },
        lockdown_until: lockdown.map(at),
        pending,
        lock_due,
    }
}

/// The census repairs only toward restriction: a hold, a ban or a lockdown the verified drive row implies and the bucket lacks is applied; one the bucket has and the drive does not is REPORTED and
/// lifted by nobody; an operator's freeze and a bucket move's hold are never touched or reported; a drive with pending rows is the flush's (B1, X-DELTA-4PD2-5).
#[test]
fn arch31_4p_the_census_repairs_only_toward_restriction_and_reports_the_rest() {
    let lapsed = facts("active", Some(500_000), None, false);
    let paid = facts("active", Some(2_000_000), None, false);
    let (b, h) = (bucket(), Holds::default());
    // a lost restrict: the drive is lapsed and the bucket has no unpaid hold
    let a = audit(&census(lapsed, None, false, true), &b, &h);
    assert_eq!(
        a,
        Audit {
            repairs: vec![Repair::Hold(Why::Unpaid)],
            reports: vec![]
        }
    );
    // the lock, the notice
    let a = audit(
        &census(
            facts("archived", Some(500_000), None, true),
            None,
            false,
            true,
        ),
        &b,
        &h,
    );
    assert_eq!(a.repairs, [Repair::Hold(Why::Archived), Repair::Hold(Why::LockdownPending)], "an archived drive with a pending notice: the unpaid hold is not implied (it is locked, not lapsed-active)");
    // a lost ban and a lost lockdown clock
    let banned = facts("active", Some(2_000_000), Some((1_500_000, true)), false);
    let a = audit(&census(banned, Some(1_100_000), false, true), &b, &h);
    assert_eq!(
        a.repairs,
        [
            Repair::Ban {
                until: at(1_500_000)
            },
            Repair::Lockdown {
                until: at(1_100_000)
            }
        ]
    );
    // the bucket is stricter than a paid drive: said, never lifted
    let mut strict = Holds::default();
    strict.hold(ReadOnlyWhy::Unpaid);
    let mut sb = bucket();
    sb.ban_until = Some(9);
    sb.lockdown_until = Some(2_000_000);
    let a = audit(&census(paid, None, false, true), &sb, &strict);
    assert!(a.repairs.is_empty(), "{a:?}");
    assert_eq!(a.reports.len(), 3, "{a:?}");
    assert!(a
        .reports
        .iter()
        .all(|r| matches!(r, Report::OrphanRestrict(_))));
    // an operator's freeze and a bucket move are nobody's to report
    let mut operator = Holds::default();
    operator.hold(ReadOnlyWhy::Operator);
    operator.hold(ReadOnlyWhy::Moving);
    assert_eq!(
        audit(&census(paid, None, false, true), &bucket(), &operator),
        Audit::default()
    );
    // pending rows: the flush's
    assert_eq!(
        audit(&census(lapsed, None, true, true), &b, &h),
        Audit::default()
    );
    // an ended lockdown clock in the bucket is no orphan
    let mut ended = bucket();
    ended.lockdown_until = Some(500_000);
    assert!(
        audit(&census(paid, None, false, true), &ended, &Holds::default())
            .reports
            .is_empty()
    );
}

/// A verified, unlocked ban without its `LockDue` row (or with a quarantined one) is `ban-unscheduled`; a locked ban or one with its row is not.
#[test]
fn arch31_4p_an_unlocked_ban_without_its_timer_is_reported() {
    let unlocked = facts("active", Some(2_000_000), Some((1_500_000, false)), false);
    let locked = facts("active", Some(2_000_000), Some((1_500_000, true)), false);
    let mut b = bucket();
    b.ban_until = Some(1_500_000);
    let h = Holds::default();
    assert_eq!(
        audit(&census(unlocked, None, false, false), &b, &h).reports,
        [Report::BanUnscheduled]
    );
    assert!(audit(&census(unlocked, None, false, true), &b, &h)
        .reports
        .is_empty());
    assert!(audit(&census(locked, None, false, false), &b, &h)
        .reports
        .is_empty());
}

/// A timer's `since` is the end of the ban's grace: ahead of the clock while the ban runs (not a forger's future), and refused only after 31 days past due (4PD3B-4), where a step's age is seven days.
#[test]
fn arch31_4p_a_timer_may_be_ahead_and_lives_thirty_one_days_past_due() {
    let m = master(1, 7);
    let held = [m.clone()];
    let now = db(10_000_000);
    let timer = Step::LockDue { until: at(0) };
    assert_eq!(
        row(timer, &m, 10_000_000 + 3 * 86_400).judge(&held, now),
        Judged::Genuine,
        "a ban's grace still running"
    );
    assert_eq!(
        row(timer, &m, 10_000_000 - 31 * 86_400).judge(&held, now),
        Judged::Genuine,
        "due 31 days ago"
    );
    assert_eq!(
        row(timer, &m, 10_000_000 - 31 * 86_400 - 1).judge(&held, now),
        Judged::Stale,
        "a replayed old row leaves"
    );
    assert_eq!(
        row(timer, &m, 10_000_000 - 8 * 86_400).judge(&held, now),
        Judged::Genuine,
        "older than a step may be"
    );
    let forged = Row {
        mac: "x".into(),
        ..row(timer, &m, 10_000_000)
    };
    assert_eq!(forged.judge(&held, now), Judged::Forged);
}

/// Rows are applied in `id` order whatever order they were read in: a later row is never applied before an earlier one, so a lift that follows a hold in id order lifts it and the same two in the other
/// order leave it held (B1, "rows are applied in id order, so a repeated or raced flush converges").
#[test]
fn arch31_4p_rows_are_applied_in_id_order_whatever_order_they_come_in() {
    let m = master(1, 7);
    let held = [m.clone()];
    // an active, paid drive that has a lockdown notice and then has none: hold (id 5) then lift (id 6) is justified only as the lift
    let f = facts("active", Some(2_000_000), None, false);
    let rows = vec![
        pending(7, Step::LockdownUntil(at(1_000_100)), &m, 999_000),
        pending(6, Step::Lift(Why::LockdownPending), &m, 999_000),
        pending(5, Step::LockdownUntil(at(1_000_050)), &m, 999_000),
    ];
    let p = plan_at(&rows, &held, &f);
    assert_eq!(
        p.apply.iter().map(|r| r.id).collect::<Vec<_>>(),
        [5, 6, 7],
        "id order, not read order"
    );
    let (mut b, mut h) = (bucket(), Holds::default());
    h.hold(ReadOnlyWhy::LockdownPending);
    apply_plan(&p, &mut b, &mut h, None);
    assert_eq!(
        b.lockdown_until,
        Some(1_000_100),
        "the later pause won and the earlier never shortened it"
    );
    assert!(!h.has(ReadOnlyWhy::LockdownPending));
}
