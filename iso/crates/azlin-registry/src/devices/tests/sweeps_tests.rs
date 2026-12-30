//! The regular work: devices that nobody let in, and revocations that nobody can ask for any more.

use azlin_keys::Span;
use azlin_regbase::{AccountId, AccountKind, AccountRole, CredentialNonce, DeviceId, MemberId};

use super::support::*;
use crate::apply::Applied;
use crate::devices::{sweep_revocations, RevocationSweep, PENDING_BEGIN_TTL};
use crate::rows::{DeviceState, MemberState, RevocationRow, RevocationSubject, RevokeReason};
use crate::store::{Change, PageLimit, RegistryRead};

/// Whoever is let in by nobody is out after some days, the oldest first, in every account. On the last day of that time he still
/// waits.
#[test]
fn s9c_08_a_begin_nobody_approves_expires() {
    assert_eq!(PENDING_BEGIN_TTL, Span::days(7));
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    let mut asked: Vec<(u64, DeviceId)> = Vec::new();
    for (days, member) in [
        (10, alice),
        (9, bob),
        (8, alice),
        (7, bob),
        (3, alice),
        (0, bob),
    ] {
        asked.push((days, w.asked_days_ago(account, member, days)));
    }
    let elsewhere = AccountId::from_bytes([0x66; 16]);
    let carol = MemberId::from_bytes([0x67; 16]);
    let account_row = w.f.account_row(elsewhere, AccountKind::Personal);
    let member_row =
        w.f.member_row(elsewhere, carol, AccountRole::Owner, MemberState::Active);
    w.f.reg.seed(&[
        Change::PutAccount(account_row),
        Change::PutMember(member_row),
    ]);
    let carols = w.asked_days_ago(elsewhere, carol, 20);

    let first = w.sweep(NOW, 1);
    assert_eq!((first.reply.expired, first.reply.more), (1, true));
    assert!(first.events.is_empty() && first.effects.is_empty());
    assert_eq!(w.device(carols).state, DeviceState::Revoked);
    let why = w.f.reg.revocation(&RevocationSubject::Device(carols));
    let why = why.unwrap().unwrap();
    assert_eq!(
        (why.reason, why.at),
        (RevokeReason::NeverApproved, day(NOW))
    );

    let are_out_from = |w: &World, days: u64| {
        for (asked, id) in &asked {
            let state = if *asked >= days {
                DeviceState::Revoked
            } else {
                DeviceState::Pending
            };
            assert_eq!(w.device(*id).state, state, "{asked} days");
        }
    };
    assert_eq!(w.sweep(NOW, 2).reply.expired, 2);
    are_out_from(&w, 9);
    let third = w.sweep(NOW, 50);
    assert_eq!((third.reply.expired, third.reply.more), (1, false));
    are_out_from(&w, 8);
    let quiet = w.sweep(NOW, 50);
    assert_eq!(quiet.reply.expired, 0);
    assert_no_effect(&quiet);
    assert_eq!(w.sweep(NOW + DAY, 50).reply.expired, 1);
    are_out_from(&w, 7);
}

/// A device that somebody has let in is never forgotten, also when its waiting time was over long ago: the team log says when it
/// counts. No clock lets it in here either.
#[test]
fn s9c_08_only_a_begin_nobody_approved_expires() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let mut others = Vec::new();
    for (state, hold_until) in [
        (DeviceState::Active, None),
        (DeviceState::Revoked, None),
        (DeviceState::Pending, Some(at(NOW + 3_600))),
        (DeviceState::Pending, Some(at(NOW - 28 * DAY))),
    ] {
        let id = w.asked_days_ago(account, alice, 30);
        w.edit_device(id, |row| {
            row.state = state;
            row.hold_until = hold_until;
        });
        others.push(w.device(id));
    }
    let nobody_let_it_in = w.asked_days_ago(account, alice, 30);
    let swept = w.sweep(NOW, 50);
    assert_eq!(swept.reply.expired, 1);
    assert_eq!(w.device(nobody_let_it_in).state, DeviceState::Revoked);
    for row in others {
        assert_eq!(w.device(row.device), row);
    }
}

/// A thousand of them go in runs of fifty, those with the lower numbers first when the days are the same.
#[test]
fn s9c_21_sweeps_are_bounded_and_resumable() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let mut expected: Vec<(core::cmp::Reverse<u64>, DeviceId)> = Vec::new();
    for n in 0..1_000 {
        let days = 8 + n % 100;
        let id = w.asked_days_ago(account, alice, days);
        expected.push((core::cmp::Reverse(days), id));
    }
    expected.sort();
    for run in 1..=20 {
        let swept = w.sweep(NOW, 50);
        assert_eq!((swept.reply.expired, swept.reply.more), (50, true));
        // each has its own row and the reason
        assert_eq!(swept.changes.len(), 100);
        for (n, (_, id)) in expected.iter().enumerate() {
            let state = if n < run * 50 {
                DeviceState::Revoked
            } else {
                DeviceState::Pending
            };
            assert_eq!(w.device(*id).state, state, "run {run}, device {n}");
        }
    }
    let last = w.sweep(NOW, 50);
    assert_eq!((last.reply.expired, last.reply.more), (0, false));
    assert_no_effect(&last);
}

fn sweeps_revocations(w: &mut World, unix: u64, limit: usize) -> Applied<RevocationSweep> {
    let ctx = w.next(unix);
    let limit = PageLimit::new(limit).unwrap();
    let applied = sweep_revocations(&w.f.reg, &ctx, limit).unwrap();
    w.f.commit(&applied).unwrap();
    applied
}

/// The revocation of a credential goes on its day, the oldest first. The one of a device has no day and stays.
#[test]
fn s9c_15_a_revocation_goes_on_its_day_and_not_before() {
    let mut w = World::business();
    let nonce = |n: u8| RevocationSubject::CredentialNonce(CredentialNonce::from_bytes([n; 16]));
    let row = |subject, prune_after| {
        Change::PutRevocation(RevocationRow {
            subject,
            at: day(NOW),
            reason: RevokeReason::Compromised,
            prune_after,
        })
    };
    let first_day = day(NOW).start().as_secs();
    let mut rows: Vec<Change> = (1..=4u8)
        .map(|n| row(nonce(n), Some(day(NOW + u64::from(n) * DAY))))
        .collect();
    let stays = RevocationSubject::Device(w.active_device(w.alice));
    rows.push(row(stays, None));
    w.f.reg.seed(&rows);

    let early = sweeps_revocations(&mut w, first_day + DAY - 1, 10);
    assert_eq!((early.reply.pruned, early.reply.more), (0, false));
    assert_no_effect(&early);
    let on_its_day = sweeps_revocations(&mut w, first_day + DAY, 10);
    assert_eq!(on_its_day.reply.pruned, 1);
    assert_eq!(on_its_day.changes, [Change::DeleteRevocation(nonce(1))]);
    let two = sweeps_revocations(&mut w, first_day + 10 * DAY, 2);
    assert_eq!((two.reply.pruned, two.reply.more), (2, true));
    let gone = [nonce(2), nonce(3)].map(Change::DeleteRevocation);
    assert_eq!(two.changes, gone);
    let last = sweeps_revocations(&mut w, first_day + 100 * DAY, 2);
    assert_eq!((last.reply.pruned, last.reply.more), (1, false));
    assert!(w.f.reg.revocation(&stays).unwrap().is_some());
    assert_no_effect(&sweeps_revocations(&mut w, first_day + 200 * DAY, 2));
}
