use super::*;

const DAY: Day = Day(20_806); // 2026-12-19

fn usd() -> Currency {
    Currency::parse("USD").expect("USD")
}

fn src(s: &str) -> Source {
    Source(s.to_string())
}

fn units(n: u64) -> Micros {
    Micros::units(n).expect("units")
}

fn funded(n: u64) -> Ledger {
    let mut l = Ledger::new(usd(), DAY);
    applied(l.apply(Event::Deposit { source: src("dep"), amount: units(n) }, DAY));
    l
}

fn applied(o: Outcome) -> Vec<Row> {
    match o {
        Outcome::Applied(rows) => rows,
        other => panic!("expected rows, got {other:?}"),
    }
}

fn refused(o: Outcome) -> Refusal {
    match o {
        Outcome::Refused(r) => r,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn hold(l: &mut Ledger, source: &str, project: &str, estimate: u64) -> Outcome {
    l.apply(
        Event::Hold {
            source: src(source),
            job: format!("job-{source}"),
            project: project.into(),
            estimate: Micros(estimate),
            factor: HOLD_FACTOR_KNOWN,
            min: Micros(360),
        },
        DAY,
    )
}

fn hold_id(rows: &[Row]) -> HoldId {
    match &rows[0].kind {
        RowKind::Hold { hold, .. } => *hold,
        other => panic!("expected a hold row, got {other:?}"),
    }
}

#[test]
fn once_the_same_source_again_is_a_repeat() {
    let mut l = funded(10);
    assert_eq!(l.apply(Event::Deposit { source: src("dep"), amount: units(10) }, DAY), Outcome::Repeat);
    assert_eq!(l.balance(), units(10));
}

#[test]
fn once_a_refused_source_may_apply_after_a_top_up() {
    let mut l = Ledger::new(usd(), DAY);
    let r = refused(hold(&mut l, "h1", "azul", 1_000_000));
    assert!(matches!(r, Refusal::Spend { bound: Bound::Balance, .. }));
    applied(l.apply(Event::Deposit { source: src("dep"), amount: units(3) }, DAY));
    let rows = applied(hold(&mut l, "h1", "azul", 1_000_000));
    assert_eq!(rows[0].amount, Micros(1_500_000));
}

#[test]
fn bounded_a_hold_is_the_estimate_times_the_factor() {
    let mut l = funded(10);
    let rows = applied(hold(&mut l, "h1", "azul", 100_000));
    assert_eq!(rows[0].amount, Micros(150_000));
    assert_eq!(l.held(), Micros(150_000));
    assert_eq!(l.available(), Micros(9_850_000));
}

#[test]
fn bounded_a_hold_shrinks_to_the_project_limit() {
    let mut l = funded(50);
    // Estimate 4.00, factor 1.5 = 6.00; the project limit of 5.00 caps it.
    let rows = applied(hold(&mut l, "h1", "azul", 4_000_000));
    assert_eq!(rows[0].amount, DEFAULT_LIMIT);
}

#[test]
fn bounded_a_full_project_limit_refuses_with_its_numbers() {
    let mut l = funded(50);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 4_000_000)));
    applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: Micros(4_960_000) }, DAY));
    // 0.04 is left of the project's 5.00; the job needs at least 0.10.
    let event = Event::Hold { source: src("h2"), job: "j".into(), project: "azul".into(), estimate: Micros(100_000), factor: HOLD_FACTOR_KNOWN, min: Micros(100_000) };
    let r = refused(l.apply(event, DAY));
    assert_eq!(
        r,
        Refusal::Spend {
            bound: Bound::ProjectLimit,
            needed: Micros(100_000),
            left: Micros(40_000),
            used: Micros(4_960_000),
            limit: DEFAULT_LIMIT,
            month: DAY.month(),
            project: "azul".into(),
        }
    );
    assert_eq!(r.exit_code(), 9);
    assert_eq!(l.held(), Micros::ZERO);
}

#[test]
fn bounded_the_account_limit_covers_all_projects() {
    let mut l = funded(50);
    applied(l.apply(Event::SetLimit { source: src("p"), scope: Scope::Project("a".into()), limit: Limit { monthly: units(100), on: true }, by: Actor::Owner }, DAY));
    let rows = applied(hold(&mut l, "h1", "a", 10_000_000));
    // The account limit of 5.00 caps a hold the project limit allows.
    assert_eq!(rows[0].amount, DEFAULT_LIMIT);
    let r = refused(hold(&mut l, "h2", "b", 1_000));
    assert!(matches!(r, Refusal::Spend { bound: Bound::AccountLimit, .. }), "{r:?}");
}

#[test]
fn bounded_a_limit_switched_off_leaves_the_balance_as_the_bound() {
    let mut l = funded(50);
    for scope in [Scope::Account, Scope::Project("azul".into())] {
        applied(l.apply(Event::SetLimit { source: src(&format!("{scope:?}")), scope, limit: Limit { monthly: Micros::ZERO, on: false }, by: Actor::Owner }, DAY));
    }
    let rows = applied(hold(&mut l, "h1", "azul", 100_000_000));
    assert_eq!(rows[0].amount, units(50));
}

#[test]
fn bounded_a_settled_cost_is_at_most_its_hold() {
    let mut l = funded(10);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 100_000)));
    let rows = applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: units(9) }, DAY));
    assert_eq!(rows[0].amount, Micros(150_000));
    assert_eq!(l.balance(), Micros(9_850_000));
    assert_eq!(l.held(), Micros::ZERO);
}

#[test]
fn settle_charges_the_cost_and_releases_the_rest_in_one_row() {
    let mut l = funded(10);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 100_000)));
    let rows = applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: Micros(12_300) }, DAY));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, RowKind::Settle { hold: id, released: Micros(137_700) });
    assert_eq!(l.balance(), Micros(9_987_700));
    assert_eq!(l.status(DAY).account.used, Micros(12_300));
    let again = refused(l.apply(Event::Settle { source: src("s2"), hold: id, cost: Micros(1) }, DAY));
    assert_eq!(again, Refusal::UnknownHold { hold: id.0 });
}

#[test]
fn release_gives_the_whole_hold_back() {
    let mut l = funded(10);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 100_000)));
    let rows = applied(l.apply(Event::Release { source: src("r1"), hold: id }, DAY));
    assert_eq!(rows[0].kind, RowKind::Release { hold: id });
    assert_eq!(l.balance(), units(10));
    assert_eq!(l.available(), units(10));
    assert_eq!(l.status(DAY).account.used, Micros::ZERO);
}

#[test]
fn covered_the_balance_covers_the_holds_through_a_mixed_run() {
    let mut l = funded(7);
    let mut open = Vec::new();
    for i in 0..40u64 {
        let s = format!("e{i}");
        match i % 4 {
            0 | 1 => {
                if let Outcome::Applied(rows) = hold(&mut l, &s, if i % 8 < 4 { "a" } else { "b" }, 50_000 + i * 7_000) {
                    open.push(hold_id(&rows));
                }
            }
            2 => {
                if let Some(id) = open.pop() {
                    applied(l.apply(Event::Settle { source: src(&s), hold: id, cost: Micros(30_000 + i) }, DAY));
                }
            }
            _ => {
                applied(l.apply(Event::StorageDay { source: src(&s), namespace: "cache".into(), project: "a".into(), cost: Micros(90_000) }, DAY));
            }
        }
        assert!(l.balance() >= l.held(), "step {i}: balance {} held {}", l.balance(), l.held());
    }
}

#[test]
fn owner_raises_and_a_grant_only_lowers() {
    let mut l = funded(10);
    let raise = Limit { monthly: units(20), on: true };
    let r = refused(l.apply(Event::SetLimit { source: src("g1"), scope: Scope::Account, limit: raise, by: Actor::Grant }, DAY));
    assert_eq!(r, Refusal::OwnerOnly { scope: Scope::Account });
    let off = Limit { monthly: units(1), on: false };
    assert!(matches!(refused(l.apply(Event::SetLimit { source: src("g2"), scope: Scope::Account, limit: off, by: Actor::Grant }, DAY)), Refusal::OwnerOnly { .. }));
    let lower = Limit { monthly: units(2), on: true };
    applied(l.apply(Event::SetLimit { source: src("g3"), scope: Scope::Account, limit: lower, by: Actor::Grant }, DAY));
    assert_eq!(l.status(DAY).account.limit, lower);
    applied(l.apply(Event::SetLimit { source: src("o1"), scope: Scope::Account, limit: raise, by: Actor::Owner }, DAY));
    assert_eq!(l.status(DAY).account.limit, raise);
}

#[test]
fn owner_a_refused_grant_leaves_the_projects_as_they_were() {
    let mut l = funded(10);
    let raise = Limit { monthly: units(20), on: true };
    refused(l.apply(Event::SetLimit { source: src("g1"), scope: Scope::Project("new".into()), limit: raise, by: Actor::Grant }, DAY));
    assert!(l.status(DAY).projects.is_empty());
}

#[test]
fn a_limit_above_the_largest_is_refused() {
    let mut l = funded(1);
    let r = refused(l.apply(Event::SetLimit { source: src("o"), scope: Scope::Account, limit: Limit { monthly: Micros(MAX_LIMIT.0 + 1), on: true }, by: Actor::Owner }, DAY));
    assert_eq!(r, Refusal::LimitTooHigh { max: MAX_LIMIT });
}

#[test]
fn a_new_month_starts_the_limit_again() {
    let mut l = funded(50);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 4_000_000)));
    applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: DEFAULT_LIMIT }, DAY));
    assert!(matches!(refused(hold(&mut l, "h2", "azul", 1_000)), Refusal::Spend { .. }));
    let january = Day::from_date(2027, 1, 1).expect("date");
    let rows = applied(l.apply(Event::Hold { source: src("h3"), job: "j".into(), project: "azul".into(), estimate: Micros(1_000), factor: HOLD_FACTOR_KNOWN, min: Micros(360) }, january));
    assert_eq!(rows[0].amount, Micros(1_500));
    assert_eq!(l.status(january).account.used, Micros(1_500));
}

#[test]
fn storage_beyond_the_balance_is_owed_and_the_next_deposit_pays_it() {
    let mut l = funded(1);
    let rows = applied(l.apply(Event::StorageDay { source: src("d1"), namespace: "tools".into(), project: "azul".into(), cost: Micros(1_250_000) }, DAY));
    assert_eq!(rows[0].kind, RowKind::StorageDay { namespace: "tools".into(), project: "azul".into(), owed: Micros(250_000) });
    assert_eq!(l.balance(), Micros::ZERO);
    assert_eq!(l.owed(), Micros(250_000));
    assert!(!l.storage_writable("azul", DAY));
    let rows = applied(l.apply(Event::Deposit { source: src("d2"), amount: units(5) }, DAY));
    assert_eq!(rows[0].kind, RowKind::Deposit { owed_paid: Micros(250_000) });
    assert_eq!(l.balance(), Micros(4_750_000));
    assert_eq!(l.owed(), Micros::ZERO);
    assert!(l.storage_writable("azul", DAY));
}

#[test]
fn storage_counts_against_the_limit_and_stops_writes_at_it() {
    let mut l = funded(50);
    applied(l.apply(Event::StorageDay { source: src("d1"), namespace: "cache".into(), project: "azul".into(), cost: DEFAULT_LIMIT }, DAY));
    assert!(!l.storage_writable("azul", DAY));
    assert_eq!(l.status(DAY).account.used, DEFAULT_LIMIT);
}

#[test]
fn notices_come_at_30_and_75_days_and_deletion_at_90() {
    let mut l = funded(1);
    applied(l.apply(Event::StorageDay { source: src("d1"), namespace: "cache".into(), project: "azul".into(), cost: units(2) }, DAY));
    let since = l.blocked_since().expect("blocked");
    assert_eq!(l.storage_notice(since.plus(29), None), None);
    let first = l.storage_notice(since.plus(30), None).expect("first");
    assert_eq!(first.kind, NoticeKind::First);
    assert_eq!(first.delete_on, since.plus(90));
    assert_eq!(l.storage_notice(since.plus(40), Some(NoticeKind::First)), None);
    assert_eq!(l.storage_notice(since.plus(75), Some(NoticeKind::First)).map(|n| n.kind), Some(NoticeKind::Second));
    assert_eq!(l.storage_notice(since.plus(90), Some(NoticeKind::Second)).map(|n| n.kind), Some(NoticeKind::Delete));
    assert_eq!(l.storage_notice(since.plus(95), Some(NoticeKind::Delete)), None);
    applied(l.apply(Event::Deposit { source: src("d2"), amount: units(5) }, since.plus(50)));
    assert_eq!(l.blocked_since(), None);
    assert_eq!(l.storage_notice(since.plus(90), None), None);
}

#[test]
fn refunds_stay_within_the_available_amount() {
    let mut l = funded(10);
    applied(hold(&mut l, "h1", "azul", 1_000_000));
    let r = refused(l.apply(Event::Refund { source: src("f1"), amount: units(9) }, DAY));
    assert_eq!(r, Refusal::RefundAboveAvailable { available: Micros(8_500_000) });
    applied(l.apply(Event::Refund { source: src("f2"), amount: units(8) }, DAY));
    assert_eq!(l.balance(), units(2));
}

#[test]
fn names_are_checked_and_projects_are_capped() {
    let mut l = funded(10);
    assert!(matches!(refused(hold(&mut l, "h1", "", 1)), Refusal::BadName { .. }));
    assert!(matches!(refused(hold(&mut l, "h2", "has space", 1)), Refusal::BadName { .. }));
    assert!(matches!(refused(hold(&mut l, "h3", &"x".repeat(MAX_NAME + 1), 1)), Refusal::BadName { .. }));
    for i in 0..MAX_PROJECTS {
        applied(l.apply(Event::SetLimit { source: src(&format!("p{i}")), scope: Scope::Project(format!("p{i}")), limit: Limit { monthly: units(1), on: true }, by: Actor::Grant }, DAY));
    }
    let r = refused(l.apply(Event::SetLimit { source: src("one-more"), scope: Scope::Project("one-more".into()), limit: Limit::default(), by: Actor::Owner }, DAY));
    assert_eq!(r, Refusal::Full { what: "projects", max: MAX_PROJECTS });
}

/// `n` applied events that the ring remembers: holds and their releases, in turn, with
/// sources that start with `tag`.
fn churn(l: &mut Ledger, tag: &str, n: usize) {
    let mut open = None;
    for i in 0..n {
        match open.take() {
            None => open = Some(hold_id(&applied(hold(l, &format!("{tag}{i}"), "azul", 1_000)))),
            Some(id) => {
                applied(l.apply(Event::Release { source: src(&format!("{tag}{i}")), hold: id }, DAY));
            }
        }
    }
}

#[test]
fn the_seen_ring_is_bounded() {
    let mut l = funded(10);
    for i in 0..(MAX_SEEN + 10) {
        let lower = Limit { monthly: DEFAULT_LIMIT, on: true };
        applied(l.apply(Event::SetLimit { source: src(&format!("l{i}")), scope: Scope::Account, limit: lower, by: Actor::Grant }, DAY));
    }
    assert_eq!(l.seen.len(), MAX_SEEN);
    // The deposit is kept outside of the ring.
    assert_eq!(l.kept.len(), 1);
}

#[test]
fn once_a_deposit_replayed_after_5000_other_events_is_a_repeat() {
    let mut l = funded(10);
    applied(l.apply(Event::Deposit { source: src("redeem-X"), amount: units(5) }, DAY));
    churn(&mut l, "c", 5000);
    assert_eq!(l.balance(), units(15));
    assert_eq!(l.apply(Event::Deposit { source: src("redeem-X"), amount: units(5) }, DAY), Outcome::Repeat);
    assert_eq!(l.apply(Event::Deposit { source: src("dep"), amount: units(10) }, DAY), Outcome::Repeat);
    assert_eq!(l.balance(), units(15));
}

#[test]
fn once_a_refund_replayed_after_5000_other_events_is_a_repeat() {
    let mut l = funded(10);
    applied(l.apply(Event::Refund { source: src("f1"), amount: units(3) }, DAY));
    churn(&mut l, "c", 5000);
    assert_eq!(l.apply(Event::Refund { source: src("f1"), amount: units(3) }, DAY), Outcome::Repeat);
    assert_eq!(l.balance(), units(7));
}

#[test]
fn once_a_storage_day_replayed_after_5000_other_events_is_a_repeat() {
    let mut l = funded(10);
    let day = || Event::StorageDay { source: src("cache-2026-12-19"), namespace: "cache".into(), project: "azul".into(), cost: Micros(90_000) };
    applied(l.apply(day(), DAY));
    churn(&mut l, "c", 5000);
    assert_eq!(l.apply(day(), DAY), Outcome::Repeat);
    assert_eq!(l.balance(), Micros(9_910_000));
}

#[test]
fn once_an_open_hold_replayed_after_5000_other_events_is_a_repeat() {
    let mut l = funded(10);
    let id = hold_id(&applied(hold(&mut l, "long", "azul", 100_000)));
    churn(&mut l, "c", 5000);
    assert_eq!(hold(&mut l, "long", "azul", 100_000), Outcome::Repeat);
    assert_eq!(l.held(), Micros(150_000));
    // Once settled, a late replay of its settle names a closed hold and moves nothing.
    applied(l.apply(Event::Settle { source: src("s-long"), hold: id, cost: Micros(10_000) }, DAY));
    churn(&mut l, "d", 5000);
    assert_eq!(refused(l.apply(Event::Settle { source: src("s-long"), hold: id, cost: Micros(10_000) }, DAY)), Refusal::UnknownHold { hold: id.0 });
    assert_eq!(l.balance(), Micros(9_990_000));
    assert!(l.open.is_empty());
}

#[test]
fn once_a_refused_deposit_leaves_its_source_free() {
    let mut l = funded(10);
    let big = Event::Deposit { source: src("big"), amount: Micros(u64::MAX) };
    assert_eq!(refused(l.apply(big, DAY)), Refusal::Overflow);
    assert!(!l.is_repeat(&src("big")));
}

#[test]
fn rows_carry_a_running_sequence_and_the_balance_after() {
    let mut l = funded(10);
    let rows = applied(hold(&mut l, "h1", "azul", 100_000));
    assert_eq!(rows[0].seq, 2);
    assert_eq!(rows[0].balance, units(10));
    assert_eq!(rows[0].held, Micros(150_000));
    assert_eq!(rows[0].source, src("h1"));
}

#[test]
fn a_new_account_has_the_default_limit_switched_on() {
    let l = Ledger::new(usd(), DAY);
    let s = l.status(DAY);
    assert_eq!(s.account.limit, Limit { monthly: units(5), on: true });
    assert_eq!(s.currency, usd());
    assert!(!s.storage_writable);
}
