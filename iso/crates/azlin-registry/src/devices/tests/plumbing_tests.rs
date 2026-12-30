//! What all steps have in common: two servers end alike, a store that fails is no answer, each refusal has its own word, and the
//! rows hold no address and no free text.

use std::collections::BTreeSet;

use azlin_regbase::SmallText;

use super::support::*;
use crate::apply::{refusal_defects, ApplyCtx, Code, Refusal};
use crate::columns::{ColumnKind, TimeKind, REGISTRY_COLUMNS};
use crate::devices::{
    begin, revoke_member, sweep_begins, sweep_revocations, DeviceOutcome, DeviceRefusal,
    EnrollBegin,
};
use crate::digest::registry_digest;
use crate::error::{ApplyError, StoreError};
use crate::rows::{EnrolledBy, RevocationRow, RevocationSubject, RevokeReason};
use crate::store::{Change, Overlay, PageLimit, RegistryRead};
use crate::testkit::{check_fixture_invariants, CountingRead, FaultyRead, SeededRng};

/// One step, with the numbers drawn before.
#[derive(Clone, Debug)]
enum Step {
    Begin(EnrollBegin),
    MemberGoes(usize),
    Begins(usize),
    Revocations(usize),
}

/// A step out of the numbers of `rng`: new devices, the same ones again, some with the keys of another one, and in between the
/// regular work and somebody who leaves.
fn step(rng: &mut SeededRng, w: &World, pool: &[NewDevice]) -> Step {
    let some = |rng: &mut SeededRng, of: usize| rng.below(of as u64) as usize;
    let members = [w.owner, w.admin, w.alice, w.bob];
    match rng.below(20) {
        0 => Step::MemberGoes(some(rng, 2)),
        1..=3 => Step::Begins(1 + some(rng, 5)),
        4 => Step::Revocations(1 + some(rng, 5)),
        _ => {
            let new = &pool[some(rng, pool.len())];
            let mut cmd = w.asks(members[some(rng, members.len())], new);
            if rng.below(8) == 0 {
                cmd.keys = pool[0].keys.clone();
            }
            Step::Begin(cmd)
        }
    }
}

/// What a step did, as text, so that the answers of all kinds of steps can lie in one list.
fn does(w: &mut World, unix: u64, step: &Step) -> String {
    match step {
        Step::Begin(cmd) => format!("{:?}", w.run(unix, cmd)),
        Step::MemberGoes(which) => {
            let ctx = w.next(unix);
            let member = [w.alice, w.bob][*which];
            let why = RevokeReason::MemberRemoved;
            let out = revoke_member(&w.f.reg, &ctx, &w.account, &member, why).unwrap();
            w.f.commit(&out).unwrap();
            format!("{out:?}")
        }
        Step::Begins(limit) => format!("{:?}", w.sweep(unix, *limit)),
        Step::Revocations(limit) => {
            let ctx = w.next(unix);
            let limit = PageLimit::new(*limit).unwrap();
            let out = sweep_revocations(&w.f.reg, &ctx, limit).unwrap();
            w.f.commit(&out).unwrap();
            format!("{out:?}")
        }
    }
}

/// Two servers that hear the same two hundred steps have the same rows and the same answers.
#[test]
fn s9c_19_apply_is_deterministic_and_pure() {
    let pool: Vec<NewDevice> = (1..=24).map(new_device).collect();
    for seed in [3, 11, 29] {
        let mut rng = SeededRng::new(seed);
        let (mut one, mut other) = (World::business(), World::business());
        let (mut done, mut refused) = (0, 0);
        for n in 0..200 {
            let unix = NOW + n * 5 * 3_600;
            let step = step(&mut rng, &one, &pool);
            let says = does(&mut one, unix, &step);
            assert_eq!(says, does(&mut other, unix, &step), "seed {seed}, {step:?}");
            if says.contains("reply: Done") {
                done += 1;
            }
            if says.contains("reply: Refused") {
                refused += 1;
            }
        }
        assert_eq!(
            registry_digest(&one.f.reg).unwrap(),
            registry_digest(&other.f.reg).unwrap(),
            "seed {seed}"
        );
        assert!(
            done >= 10 && refused >= 10,
            "seed {seed}: {done} steps are done and {refused} refused"
        );
        check_fixture_invariants(&one.f.reg).unwrap_or_else(|why| panic!("seed {seed}: {why}"));
    }
}

/// Every read of a step fails once. That is an error of the store each time, and never "there is no such row".
fn every_failed_read_is_an_error(
    w: &World,
    what: &str,
    does: impl Fn(&dyn RegistryRead, &ApplyCtx) -> Result<bool, ApplyError>,
) {
    let ctx = w.f.ctx(w.index + 1, NOW);
    let counting = CountingRead::new(&w.f.reg);
    assert!(
        does(&counting, &ctx).unwrap(),
        "{what} has to change something"
    );
    let reads = counting.total();
    assert!(reads >= 1, "{what}");
    for nth in 1..=reads {
        assert_eq!(
            does(&FaultyRead::new(&w.f.reg, nth), &ctx),
            Err(ApplyError::Store(StoreError::Unavailable)),
            "{what}, read {nth} of {reads}"
        );
    }
}

#[test]
fn s9c_20_a_store_failure_is_an_error() {
    let mut w = World::business();
    let (account, alice, bob) = (w.account, w.alice, w.bob);
    w.asked_days_ago(account, bob, 9);
    let old = RevocationRow {
        subject: RevocationSubject::Device(w.active_device(alice)),
        at: day(NOW),
        reason: RevokeReason::Compromised,
        prune_after: Some(day(NOW)),
    };
    w.f.reg.seed(&[Change::PutRevocation(old)]);
    let cmd = w.asks(alice, &new_device(1));

    every_failed_read_is_an_error(&w, "a new device", |view, ctx| {
        let applied = begin(&view, ctx, &word_for(&cmd), &w.rules, &cmd)?;
        Ok(!applied.changes.is_empty())
    });
    every_failed_read_is_an_error(&w, "somebody goes", |view, ctx| {
        let applied = revoke_member(&view, ctx, &account, &bob, RevokeReason::MemberRemoved)?;
        Ok(!applied.changes.is_empty())
    });
    every_failed_read_is_an_error(&w, "nobody let it in", |view, ctx| {
        let applied = sweep_begins(&view, ctx, PageLimit::MAX)?;
        Ok(!applied.changes.is_empty())
    });
    every_failed_read_is_an_error(&w, "an old revocation", |view, ctx| {
        let applied = sweep_revocations(&view, ctx, PageLimit::MAX)?;
        Ok(!applied.changes.is_empty())
    });
}

/// The leader looks at a step before it is written, over the rows of the steps before it.
#[test]
fn s9c_19_a_dry_run_over_an_overlay_sees_the_earlier_entries() {
    let w = World::business();
    let cmd = w.asks(w.alice, &new_device(61));
    let ctx = w.f.ctx(1, NOW);
    let mut seen = Overlay::new(&w.f.reg);
    let word = word_for(&cmd);
    let first = begin(&seen, &ctx, &word, &w.rules, &cmd).unwrap();
    assert!(!first.changes.is_empty());
    seen.push(&first.changes);
    let second = begin(&seen, &ctx, &word, &w.rules, &cmd).unwrap();
    assert_eq!(second.reply, first.reply);
    assert_no_effect(&second);
    assert!(w.f.reg.device(&cmd.device).unwrap().is_none());
}

/// The code and the word of a refusal. A new one without a line here does not compile.
fn expected(refusal: DeviceRefusal) -> (Code, &'static str) {
    match refusal {
        DeviceRefusal::NobodyVouches => (Code::Forbidden, "nobody_vouches"),
        DeviceRefusal::DevicesFull => (Code::QuotaExceeded, "devices_full"),
        DeviceRefusal::TooManyPending => (Code::RetryAfter, "too_many_pending"),
        DeviceRefusal::DeviceExists => (Code::Conflict, "device_exists"),
        DeviceRefusal::CredentialsRevoked => (Code::Revoked, "credentials_revoked"),
        DeviceRefusal::NoSuchAccount => (Code::NotFound, "no_such_account"),
        DeviceRefusal::NoSuchMember => (Code::NotFound, "no_such_member"),
        DeviceRefusal::MemberNotActive => (Code::Forbidden, "member_not_active"),
        DeviceRefusal::NotAPerson => (Code::Forbidden, "not_a_person"),
    }
}

#[test]
fn s9c_24_every_refusal_has_a_code_and_its_own_word() {
    let all = [
        DeviceRefusal::NobodyVouches,
        DeviceRefusal::DevicesFull,
        DeviceRefusal::TooManyPending,
        DeviceRefusal::DeviceExists,
        DeviceRefusal::CredentialsRevoked,
        DeviceRefusal::NoSuchAccount,
        DeviceRefusal::NoSuchMember,
        DeviceRefusal::MemberNotActive,
        DeviceRefusal::NotAPerson,
    ];
    let mut words = BTreeSet::new();
    for refusal in all {
        assert!(refusal_defects(&refusal).is_empty(), "{refusal:?}");
        let (code, word) = expected(refusal);
        assert_eq!((refusal.code(), refusal.reason()), (code, word));
        assert!(refusal.spent_nothing());
        assert!(words.insert(word), "{word} is used twice");
    }
}

/// The tables that this module writes say nothing about where somebody is. The one exact time is the end of a waiting time.
#[test]
fn s9c_22_no_address_and_no_free_text() {
    let tables = ["reg_device", "reg_revocation", "reg_account_log"];
    let columns = REGISTRY_COLUMNS.iter();
    let mut exact = Vec::new();
    for column in columns.filter(|column| tables.contains(&column.table)) {
        let name = (column.table, column.name);
        assert!(
            matches!(
                column.holds,
                ColumnKind::Id
                    | ColumnKind::Key
                    | ColumnKind::Hash
                    | ColumnKind::Sealed
                    | ColumnKind::Word
                    | ColumnKind::Count
                    | ColumnKind::Flag
                    | ColumnKind::Time
            ),
            "{name:?} holds {:?}",
            column.holds
        );
        let is_a_place =
            |part| ["ip", "addr", "address", "host", "url", "email", "text"].contains(&part);
        assert!(!column.name.split('_').any(is_a_place), "{name:?}");
        if column.time == TimeKind::Exact {
            exact.push(name);
        }
    }
    assert_eq!(exact, [("reg_device", "hold_until")]);

    // What stands in the line of a log is one of these words.
    let ways = EnrolledBy::VARIANTS.iter().map(|way| way.as_str());
    let reasons = RevokeReason::VARIANTS.iter().map(|why| why.as_str());
    for word in ways.chain(reasons) {
        assert!(SmallText::new(word).unwrap().is_word(), "{word}");
    }
}

/// The answers of the steps are compared as text above, so the text has to tell a refusal from a yes.
#[test]
fn the_text_of_an_answer_says_whether_it_was_refused() {
    let mut w = World::business();
    let (alice, new) = (w.alice, new_device(1));
    let yes = w.begin(alice, &new);
    w.takes_out(new.id);
    let no = w.begin(alice, &new);
    assert!(matches!(yes.reply, DeviceOutcome::Done(_)));
    assert!(format!("{yes:?}").contains("reply: Done"));
    assert!(format!("{no:?}").contains("reply: Refused"));
}
