//! S9C-03 (the wrap is withheld), S9C-08 (a begin nobody approves expires) and S9C-21 (the sweeps are
//! bounded and resumable): `wraps_releasable` and `sweep_holds` (planning/architecture.md section
//! 7.5 "The group withholds the wrap until `hold_until`", section 4.1 the tick, section 1.4 rule 4).

use azlin_keys::Span;
use azlin_regbase::{AccountId, DeviceId, MemberId};

use crate::devices::{
    sweep_holds, wraps_releasable, Canceller, DeviceCmd, DeviceReply, Releasable, PENDING_BEGIN_TTL,
};
use crate::entries::{LogMark, LogOf};
use crate::rows::{DeviceRow, DeviceState, RevocationSubject, RevokeReason};
use crate::store::{Change, MemRegistry, PageLimit, RegistryRead};
use crate::testkit::Fixture;
use azlin_regbase::{AccountKind, AccountRole};
use azlin_seams::Hash48;

use super::support::*;

/// S9C-03 `the_wrap_is_withheld_until_the_device_is_active` [M] (7.5 "The group withholds the wrap
/// until `hold_until`"): `Not` with the hold's end for a pending device with a hold, `Not` with none
/// for one nobody approved, `Yes` only for an active device, `Never` for a revoked one and for one
/// that does not exist; a hold that is over but not yet ended by the tick is still `Not`.
#[test]
fn s9c_03_the_wrap_is_withheld_until_the_device_is_active() {
    let mut w = World::business();
    let (account, alice, owner) = (w.account, w.alice, w.owner);
    let releasable = |w: &World, device: DeviceId| wraps_releasable(&w.f.reg, &device).unwrap();
    let n = new_device(1);
    assert_eq!(releasable(&w, n.id), Releasable::Never, "no such device");
    // an active device of the fixture
    assert_eq!(releasable(&w, w.active_device(alice)), Releasable::Yes);
    // begun, not approved: pending without a hold
    w.begin(alice, &n);
    assert_eq!(releasable(&w, n.id), Releasable::Not { until: None });
    // approved by quorum: pending with the hold's end
    w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &n)));
    let hold = at(NOW + HOLD);
    assert_eq!(releasable(&w, n.id), Releasable::Not { until: Some(hold) });
    // the hold is over, but no tick has run: the clock alone releases nothing, however far it jumps
    let active = w.active_device(alice);
    w.run(
        NOW + 10 * HOLD,
        DeviceCmd::PushSet {
            device: active,
            caller: active,
            sealed: azlin_regbase::SealedBlob::new(vec![1]).unwrap(),
        },
    );
    assert_eq!(releasable(&w, n.id), Releasable::Not { until: Some(hold) });
    // the tick is the one door
    let swept = w.sweep(NOW + 10 * HOLD, 50);
    assert_eq!(swept.reply.activated, 1);
    assert_eq!(releasable(&w, n.id), Releasable::Yes);
    // an own-device enrollment is active at once
    let m = new_device(2);
    w.enroll_own(alice, &m);
    assert_eq!(releasable(&w, m.id), Releasable::Yes);
    // a revoked device never
    let by = Canceller::Admin(owner);
    let c = new_device(3);
    w.begin(alice, &c);
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by,
        },
    );
    assert_eq!(releasable(&w, c.id), Releasable::Never);
    let revoked = w.f.add_device(account, alice, DeviceState::Revoked);
    assert_eq!(releasable(&w, revoked), Releasable::Never);
}

/// The clock alone does not let a device in whose hold stands in the team log. Example: until Sunday somebody could stop Anna's new
/// laptop, and whether anybody did is in the log. The tick settles the log first, and only then is the hold over.
#[test]
fn a_hold_that_the_log_has_not_settled_does_not_end_by_the_clock() {
    let mut w = World::business();
    let n = new_device(1);
    w.begin(w.alice, &n);
    let facts = w.quorum_facts(w.alice, &n);
    w.run(NOW, DeviceCmd::EnrollApprove(facts));
    let over = NOW + HOLD + 1;
    let mark = |settled: u64| {
        Change::PutLogMark(LogMark {
            account: w.account,
            log: LogOf::Team,
            run: Hash48::from_bytes([1; 48]),
            settled: at(settled),
            due: Some(at(NOW + HOLD)),
        })
    };
    let (before, after) = (mark(NOW), mark(over));
    // an account whose log has no mark at all: nobody has looked at the log yet
    let mut unmarked = World::business();
    let phone = unmarked.f.pending_device(w.account, w.alice, at(NOW + 5));
    let mut without = MemRegistry::new();
    let rows = [unmarked.device(phone)].map(Change::PutDevice);
    without.seed(&rows);
    unmarked.f.reg = without;
    let swept = unmarked.sweep(over, 50);
    assert_eq!((swept.reply.activated, swept.changes), (0, Vec::new()));

    w.f.reg.seed(&[before]);
    let swept = w.sweep(over, 50);
    assert_eq!((swept.reply.activated, swept.reply.more), (0, false));
    assert_eq!(
        w.f.reg.device(&n.id).unwrap().unwrap().state,
        DeviceState::Pending
    );
    // One device alone fills this page, and it cannot go on. The tick does not come back at once for the same page.
    assert!(!w.sweep(over, 1).reply.more);

    w.f.reg.seed(&[after]);
    assert_eq!(w.sweep(over, 50).reply.activated, 1);
}

/// Seeds a begin of `member` that was made `days_ago` days before `NOW` and never approved.
fn stale_begin(w: &mut Fixture, account: AccountId, member: MemberId, days_ago: u32) -> DeviceId {
    let id = w.add_device(account, member, DeviceState::Pending);
    let mut row = w.reg.device(&id).unwrap().unwrap();
    row.last_seen = day(NOW).minus_days(Span::days(days_ago)).unwrap();
    w.reg.seed(&[Change::PutDevice(row)]);
    id
}

/// S9C-08 `a_begin_nobody_approves_expires`: a pending device without a hold whose begin is more than
/// `PENDING_BEGIN_TTL` back is revoked by the sweep with the reason `NeverApproved`, oldest first, at
/// most `limit` per pass; a begin on the TTL's last day and younger ones stay.
#[test]
fn s9c_08_a_begin_nobody_approves_expires() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    assert_eq!(PENDING_BEGIN_TTL, Span::days(7));
    let ages = [10u32, 9, 8, 7, 3, 0];
    let mut begins: Vec<(u32, DeviceId)> = Vec::new();
    for (i, age) in ages.iter().enumerate() {
        let member = if i % 2 == 0 { alice } else { bob };
        begins.push((*age, stale_begin(&mut w.f, account, member, *age)));
    }
    // another account has a stale begin too: the sweep reads every account
    let other_account = AccountId::from_bytes([0x66; 16]);
    let other_row = w.f.account_row(other_account, AccountKind::Personal);
    let other_owner = azlin_regbase::MemberId::from_bytes([0x67; 16]);
    let other_member = w.f.member_row(
        other_account,
        other_owner,
        AccountRole::Owner,
        crate::rows::MemberState::Active,
    );
    w.f.reg.seed(&[
        Change::PutAccount(other_row),
        Change::PutMember(other_member),
    ]);
    let far = stale_begin(&mut w.f, other_account, other_owner, 20);
    // a pass of one row expires the oldest of them all
    let first = w.sweep(NOW, 1);
    assert_eq!(first.reply.expired, 1);
    assert!(first.reply.more, "more is due");
    assert_eq!(w.device(far).state, DeviceState::Revoked);
    let revocation =
        w.f.reg
            .revocation(&RevocationSubject::Device(far))
            .unwrap()
            .unwrap();
    assert_eq!(revocation.reason, RevokeReason::NeverApproved);
    assert_eq!(revocation.at, day(NOW));
    assert!(first.events.is_empty() && first.effects.is_empty());
    // the next pass of two takes the two oldest that are left (10 and 9 days)
    let second = w.sweep(NOW, 2);
    assert_eq!(second.reply.expired, 2);
    for (age, id) in &begins {
        let state = w.device(*id).state;
        if *age >= 9 {
            assert_eq!(state, DeviceState::Revoked, "{age} days");
        } else {
            assert_eq!(state, DeviceState::Pending, "{age} days");
        }
    }
    // a pass with room takes the last stale one (8 days) and not the one on the TTL's last day
    let third = w.sweep(NOW, 50);
    assert_eq!(third.reply.expired, 1);
    assert!(!third.reply.more);
    for (age, id) in &begins {
        let state = w.device(*id).state;
        if *age > 7 {
            assert_eq!(state, DeviceState::Revoked, "{age} days");
        } else {
            assert_eq!(
                state,
                DeviceState::Pending,
                "{age} days: a begin lives the whole TTL"
            );
        }
    }
    // nothing is left to do
    let fourth = w.sweep(NOW, 50);
    assert_eq!(fourth.reply.expired, 0);
    assert_no_effect(&fourth);
    // a day later the begin of seven days ago is stale
    let fifth = w.sweep(NOW + DAY, 50);
    assert_eq!(fifth.reply.expired, 1);
}

/// S9C-08 (continued): a device in a hold, an active device and a revoked device are never expired;
/// a begin that was approved by quorum (a hold) is not a begin nobody approved, however old its
/// `last_seen`; the holds that are over come first and share the limit.
#[test]
fn s9c_08_only_a_begin_nobody_approved_expires_and_holds_come_first() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let old = day(NOW).minus_days(Span::days(30)).unwrap();
    let seed = |w: &mut World, state: DeviceState, hold: Option<u64>| {
        let id = w.f.add_device(account, alice, state);
        let mut row = w.device(id);
        row.last_seen = old;
        row.hold_until = hold.map(at);
        w.f.reg.seed(&[Change::PutDevice(row)]);
        id
    };
    let active = seed(&mut w, DeviceState::Active, None);
    let revoked = seed(&mut w, DeviceState::Revoked, None);
    let in_hold = seed(&mut w, DeviceState::Pending, Some(NOW + 3_600));
    let due_a = seed(&mut w, DeviceState::Pending, Some(NOW - 100));
    let due_b = seed(&mut w, DeviceState::Pending, Some(NOW - 50));
    let stale: Vec<DeviceId> = (0..3)
        .map(|_| seed(&mut w, DeviceState::Pending, None))
        .collect();
    // limit 3: the two holds that are over, then one expiry
    let pass = w.sweep(NOW, 3);
    assert_eq!(pass.reply.activated, 2);
    assert_eq!(pass.reply.expired, 1);
    assert!(pass.reply.more);
    assert_eq!(w.device(due_a).state, DeviceState::Active);
    assert_eq!(w.device(due_b).state, DeviceState::Active);
    assert_eq!(w.device(active).state, DeviceState::Active);
    assert_eq!(w.device(revoked).state, DeviceState::Revoked);
    assert_eq!(w.device(in_hold).state, DeviceState::Pending);
    let expired_now = stale
        .iter()
        .filter(|id| w.device(**id).state == DeviceState::Revoked)
        .count();
    assert_eq!(expired_now, 1);
    // the next pass takes the other two
    let pass = w.sweep(NOW, 3);
    assert_eq!(pass.reply.activated, 0);
    assert_eq!(pass.reply.expired, 2);
    assert!(!pass.reply.more);
    assert_eq!(w.device(in_hold).state, DeviceState::Pending);
}

/// S9C-21 `sweeps_are_bounded_and_resumable`: with 1,000 due devices and a limit of 50, a pass
/// activates the 50 whose hold is oldest (ties by device id), the next pass continues, and
/// `changes.len()` never exceeds the limit.
#[test]
fn s9c_21_sweeps_are_bounded_and_resumable() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let mut expected: Vec<(azlin_keys::UnixTime, DeviceId)> = Vec::new();
    for i in 0..1_000u64 {
        // ten devices share each of a hundred hold times: ties are broken by the device id
        let hold = at(NOW + 10 + i % 100);
        let id = w.f.pending_device(account, alice, hold);
        expected.push((hold, id));
    }
    expected.sort();
    let now = NOW + 1_000;
    for pass in 0..20usize {
        let applied = w.sweep(now, 50);
        assert_eq!(applied.reply.activated, 50, "pass {pass}");
        assert!(applied.changes.len() <= 50, "pass {pass}");
        assert!(applied.events.is_empty(), "pass {pass}");
        assert!(applied.reply.more, "the limit was used up");
        let (done, rest) = expected.split_at((pass + 1) * 50);
        for (_, id) in done {
            assert_eq!(w.device(*id).state, DeviceState::Active, "pass {pass}");
        }
        for (_, id) in rest {
            assert_eq!(w.device(*id).state, DeviceState::Pending, "pass {pass}");
        }
    }
    let last = w.sweep(now, 50);
    assert_eq!(last.reply.activated, 0);
    assert!(!last.reply.more);
    assert_no_effect(&last);
}

/// S9C-21 (continued): the limit counts in rows, and a limit of one still makes progress: the page
/// limit of the store is the one named in the brief (`PageLimit`).
#[test]
fn s9c_21_a_limit_of_one_row_still_makes_progress() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let a = w.f.pending_device(account, alice, at(NOW + 5));
    let b = w.f.pending_device(account, alice, at(NOW + 5));
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    let ctx = w.f.ctx(w.index + 1, NOW + 5);
    let one = sweep_holds(&w.f.reg, &ctx, PageLimit::ONE).unwrap();
    assert_eq!(one.reply.activated, 1);
    match &one.changes[0] {
        Change::PutDevice(DeviceRow { device, .. }) => assert_eq!(*device, first),
        other => panic!("unexpected change {other:?}"),
    }
    w.f.commit(&one).unwrap();
    assert_eq!(w.device(first).state, DeviceState::Active);
    assert_eq!(w.device(second).state, DeviceState::Pending);
    let rest = w.sweep(NOW + 5, 1);
    assert_eq!(rest.reply.activated, 1);
    assert_eq!(w.device(second).state, DeviceState::Active);
    assert_eq!(
        reply(&w.run(
            NOW,
            DeviceCmd::PushSet {
                device: first,
                caller: first,
                sealed: azlin_regbase::SealedBlob::new(vec![7]).unwrap(),
            }
        )),
        DeviceReply::None
    );
}
