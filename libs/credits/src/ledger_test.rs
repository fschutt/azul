use super::*;
use crate::STORAGE_RULE;

const NONE_DUE: StorageDue = StorageDue { account: Micros::ZERO, project: Micros::ZERO };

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
    let mut l = Ledger::new(usd());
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
            member: None,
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
    let mut l = Ledger::new(usd());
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
    let event = Event::Hold { source: src("h2"), job: "j".into(), project: "azul".into(), member: None, estimate: Micros(100_000), factor: HOLD_FACTOR_KNOWN, min: Micros(100_000) };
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
            member: None,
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
    assert_eq!(rows[0].kind, RowKind::Settle { hold: id, job: "job-h1".into(), project: "azul".into(), released: Micros(137_700) });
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
    assert_eq!(rows[0].kind, RowKind::Release { hold: id, job: "job-h1".into() });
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
                applied(l.apply(Event::StorageDay { source: src(&s), of: DAY, project: "a".into(), cost: Micros(90_000) }, DAY));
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
    let rows = applied(l.apply(Event::Hold { source: src("h3"), job: "j".into(), project: "azul".into(), member: None, estimate: Micros(1_000), factor: HOLD_FACTOR_KNOWN, min: Micros(360) }, january));
    assert_eq!(rows[0].amount, Micros(1_500));
    assert_eq!(l.status(january).account.used, Micros(1_500));
}

#[test]
fn storage_beyond_the_balance_is_owed_and_the_next_deposit_pays_it() {
    let mut l = funded(1);
    let rows = applied(l.apply(Event::StorageDay { source: src("d1"), of: DAY, project: "azul".into(), cost: Micros(1_250_000) }, DAY));
    assert_eq!(rows[0].kind, RowKind::StorageDay { of: DAY, project: "azul".into(), owed: Micros(250_000) });
    assert_eq!(l.balance(), Micros::ZERO);
    assert_eq!(l.owed(), Micros(250_000));
    assert_eq!(l.storage("azul", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
    let rows = applied(l.apply(Event::Deposit { source: src("d2"), amount: units(5) }, DAY));
    assert_eq!(rows[0].kind, RowKind::Deposit { owed_paid: Micros(250_000) });
    assert_eq!(l.balance(), Micros(4_750_000));
    assert_eq!(l.owed(), Micros::ZERO);
    assert_eq!(l.storage("azul", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::Writable);
}

#[test]
fn storage_counts_against_the_limit_and_stops_writes_at_it() {
    let mut l = funded(50);
    applied(l.apply(Event::StorageDay { source: src("d1"), of: DAY, project: "azul".into(), cost: DEFAULT_LIMIT }, DAY));
    assert_eq!(l.storage("azul", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
    assert_eq!(l.status(DAY).account.used, DEFAULT_LIMIT);
}

fn store(l: &mut Ledger, source: &str, cost: Micros, day: Day) {
    applied(l.apply(Event::StorageDay { source: src(source), of: DAY, project: "azul".into(), cost }, day));
}

#[test]
fn storage_without_credit_is_archived_after_104_days_and_a_top_up_opens_it() {
    let mut l = funded(1);
    store(&mut l, "d1", units(2), DAY);
    for i in 0..103 {
        assert!(l.count_unpaid_day(DAY.plus(i)));
        assert!(!l.count_unpaid_day(DAY.plus(i)), "a day counts once");
        assert_eq!(l.storage("azul", DAY.plus(i), &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
    }
    assert!(l.count_unpaid_day(DAY.plus(103)));
    assert_eq!((l.unpaid_days(), l.storage("azul", DAY.plus(103), &STORAGE_RULE, NONE_DUE)), (104, StorageMode::Archived));
    applied(l.apply(Event::Deposit { source: src("d2"), amount: units(5) }, DAY.plus(110)));
    assert_eq!((l.unpaid_days(), l.storage("azul", DAY.plus(110), &STORAGE_RULE, NONE_DUE)), (0, StorageMode::Writable));
}

#[test]
fn clock_a_jump_of_a_year_counts_one_unpaid_day() {
    let mut l = funded(1);
    store(&mut l, "d1", units(2), DAY);
    assert!(l.count_unpaid_day(DAY));
    assert!(l.count_unpaid_day(DAY.plus(365)));
    assert_eq!(l.unpaid_days(), 2);
    // the clock came back: the days go on from here
    assert!(l.count_unpaid_day(DAY.plus(1)));
    assert!(!l.count_unpaid_day(DAY.plus(1)) && !l.count_unpaid_day(DAY), "no day counts twice");
    assert!(l.count_unpaid_day(DAY.plus(2)));
    assert_eq!(l.unpaid_days(), 4);
    assert_eq!(l.storage("azul", DAY.plus(1), &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
}

#[test]
fn a_used_up_limit_stops_writes_and_never_archives_storage_that_is_paid() {
    let mut l = funded(50);
    store(&mut l, "d1", DEFAULT_LIMIT, DAY);
    for i in 0..200 {
        assert!(!l.count_unpaid_day(DAY.plus(i)));
    }
    assert_eq!(l.storage("azul", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
    let january = Day::from_date(2027, 1, 1).expect("date");
    assert_eq!(l.storage("azul", january, &STORAGE_RULE, NONE_DUE), StorageMode::Writable);
}

#[test]
fn clock_a_jump_into_another_month_and_back_keeps_what_the_month_spent() {
    let mut l = funded(50);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 4_000_000)));
    applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: DEFAULT_LIMIT }, DAY));
    for (i, other) in [Day::from_date(2030, 5, 1), Day::from_date(1970, 1, 1)].into_iter().enumerate() {
        let other = other.expect("date");
        store(&mut l, &format!("d{i}"), Micros(10), other);
        assert!(matches!(refused(hold(&mut l, &format!("h{i}x"), "azul", 1_000)), Refusal::Spend { .. }), "the limit of December is used up");
    }
    assert_eq!(l.status(DAY).account.used, DEFAULT_LIMIT);
}

#[test]
fn reversed_money_leaves_the_free_balance_and_never_an_open_hold() {
    let mut l = funded(10);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 2_000_000)));
    let rows = applied(l.apply(Event::Reversal { source: src("r1"), amount: units(10) }, DAY));
    assert_eq!(rows[0].kind, RowKind::Reversal { owed: units(3) });
    assert_eq!((l.balance(), l.held(), l.owed(), l.available()), (units(3), units(3), units(3), Micros::ZERO));
    let rows = applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: units(1) }, DAY));
    // two of the three come free and pay what is owed
    assert_eq!((rows.len(), &rows[1].kind, rows[1].amount, rows[1].source.0.as_str()), (2, &RowKind::Collected, units(2), "s1+owed"));
    assert_eq!((l.balance(), l.owed()), (Micros::ZERO, units(1)));
    assert!(matches!(refused(hold(&mut l, "h2", "azul", 1)), Refusal::Spend { bound: Bound::Balance, .. }));
    applied(l.apply(Event::Deposit { source: src("d2"), amount: units(5) }, DAY));
    assert_eq!((l.balance(), l.owed()), (units(4), Micros::ZERO));
}

#[test]
fn storage_owed_while_the_balance_was_held_is_paid_once_it_is_free() {
    let mut l = funded(5);
    let id = hold_id(&applied(hold(&mut l, "h1", "azul", 5_000_000)));
    store(&mut l, "d1", Micros(100_000), DAY);
    assert_eq!((l.owed(), l.held()), (Micros(100_000), units(5)));
    applied(l.apply(Event::Settle { source: src("s1"), hold: id, cost: units(1) }, DAY));
    assert_eq!((l.balance(), l.owed()), (Micros(3_900_000), Micros::ZERO));
    assert!(!l.unpaid() && !l.count_unpaid_day(DAY));
}

#[test]
fn a_full_list_of_projects_stops_no_charge_and_lets_no_new_one_store() {
    let mut l = funded(5);
    for i in 0..MAX_PROJECTS {
        let limit = Limit { monthly: units(1), on: true };
        applied(l.apply(Event::SetLimit { source: src(&format!("p{i}")), scope: Scope::Project(format!("p{i}")), limit, by: Actor::Grant }, DAY));
    }
    assert_eq!(l.storage("one-more", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::ReadOnly);
    assert_eq!(l.storage("p7", DAY, &STORAGE_RULE, NONE_DUE), StorageMode::Writable);
    let day = Event::StorageDay { source: src("d"), of: DAY, project: "one-more".into(), cost: units(1) };
    applied(l.apply(day, DAY));
    assert_eq!((l.balance(), l.status(DAY).account.used), (units(4), units(1)));
}

#[test]
fn storage_that_is_not_charged_yet_counts_against_the_credit_and_both_limits() {
    let mut l = funded(20);
    let mode = |l: &Ledger, account: u64, project: u64| l.storage("azul", DAY, &STORAGE_RULE, StorageDue { account: Micros(account), project: Micros(project) });
    assert_eq!(mode(&l, 5_000_000, 5_000_000), StorageMode::Writable);
    assert_eq!(mode(&l, 5_000_001, 1), StorageMode::ReadOnly, "the account's limit");
    applied(l.apply(Event::SetLimit { source: src("a"), scope: Scope::Account, limit: Limit { monthly: units(50), on: true }, by: Actor::Owner }, DAY));
    assert_eq!(mode(&l, 6_000_000, 5_000_001), StorageMode::ReadOnly, "the project's");
    assert_eq!(mode(&l, 20_000_000, 1), StorageMode::Writable);
    assert_eq!(mode(&l, 20_000_001, 1), StorageMode::ReadOnly, "the balance");
}

#[test]
fn auto_a_charge_that_was_never_asked_for_leaves_the_rule_as_it_is() {
    let mut l = Ledger::new(usd());
    applied(l.apply(Event::SetAuto { source: src("on"), auto: auto(5, 10, 10), by: Actor::Owner }, DAY));
    applied(l.apply(Event::AutoStart { source: src("c") }, DAY));
    applied(l.apply(Event::AutoEnd { source: src("e"), charge: src("c"), end: ChargeEnd::Dropped }, DAY));
    assert!(l.auto().rule.on && l.auto().stopped.is_none());
    assert_eq!(l.auto_charged(DAY), Micros::ZERO);
}

#[test]
fn a_member_limit_bounds_a_hold_and_an_owner_device_has_none() {
    let mut l = funded(50);
    let ask = |l: &mut Ledger, source: &str, member: Option<&str>, estimate: u64| {
        l.apply(
            Event::Hold { source: src(source), job: source.into(), project: "azul".into(), member: member.map(Into::into), estimate: Micros(estimate), factor: 1000, min: Micros(360) },
            DAY,
        )
    };
    for scope in [Scope::Account, Scope::Project("azul".into())] {
        applied(l.apply(Event::SetLimit { source: src(&format!("{scope}")), scope, limit: Limit { monthly: units(40), on: true }, by: Actor::Owner }, DAY));
    }
    assert_eq!(applied(ask(&mut l, "a", Some("m1"), 9_000_000))[0].amount, DEFAULT_LIMIT, "the cap shrinks to the member's limit");
    let r = refused(ask(&mut l, "b", Some("m1"), 1_000));
    assert!(matches!(&r, Refusal::Spend { bound: Bound::MemberLimit, member: Some(m), .. } if m == "m1"), "{r:?}");
    assert_eq!(applied(ask(&mut l, "c", Some("m2"), 1_000_000))[0].amount, units(1));
    assert_eq!(applied(ask(&mut l, "d", None, 9_000_000))[0].amount, units(9));
    let raise = |by| Event::SetLimit { source: src("raise"), scope: Scope::Member("m1".into()), limit: Limit { monthly: units(6), on: true }, by };
    assert!(matches!(refused(l.apply(raise(Actor::Grant), DAY)), Refusal::OwnerOnly { .. }));
    applied(l.apply(raise(Actor::Owner), DAY));
    assert_eq!(applied(ask(&mut l, "e", Some("m1"), 9_000_000))[0].amount, units(1));
}

#[test]
fn the_first_deposit_fixes_the_currency() {
    let eur = Currency::parse("EUR").expect("EUR");
    let mut l = Ledger::new(usd());
    assert_eq!(l.take_currency(&eur), Ok(()));
    applied(l.apply(Event::Deposit { source: src("d"), amount: units(5) }, DAY));
    assert_eq!(l.take_currency(&usd()), Err(Refusal::Currency { account: eur.clone(), asked: usd() }));
    assert_eq!(l.currency(), &eur);
}

fn auto(below: u64, amount: u64, month_max: u64) -> AutoRule {
    AutoRule { on: true, below: units(below), amount: units(amount), month_max: units(month_max) }
}

#[test]
fn auto_is_off_by_default_and_only_an_owner_switches_it_on() {
    let mut l = Ledger::new(usd());
    assert!(!l.auto().rule.on);
    assert_eq!(l.auto_due(DAY), None);
    let set = |source: &str, by| Event::SetAuto { source: src(source), auto: auto(5, 10, 20), by };
    assert_eq!(refused(l.apply(set("a", Actor::Grant), DAY)), Refusal::AutoOwnerOnly);
    applied(l.apply(set("b", Actor::Owner), DAY));
    assert_eq!(l.auto_due(DAY), Some(units(10)));
    let off = AutoRule::default();
    applied(l.apply(Event::SetAuto { source: src("c"), auto: off, by: Actor::Grant }, DAY));
    assert_eq!(l.auto_due(DAY), None);
    let small = Event::SetAuto { source: src("d"), auto: auto(5, 10, 9), by: Actor::Owner };
    assert_eq!(refused(l.apply(small, DAY)), Refusal::AutoAmounts);
}

#[test]
fn auto_charges_one_at_a_time_and_stops_at_the_monthly_maximum() {
    let mut l = Ledger::new(usd());
    applied(l.apply(Event::SetAuto { source: src("on"), auto: auto(5, 10, 25), by: Actor::Owner }, DAY));
    for i in 0..2 {
        let charge = format!("c{i}");
        applied(l.apply(Event::AutoStart { source: src(&charge) }, DAY));
        assert_eq!(refused(l.apply(Event::AutoStart { source: src("beside") }, DAY)), Refusal::AutoNotDue, "one at a time");
        applied(l.apply(Event::AutoEnd { source: src(&format!("e{i}")), charge: src(&charge), end: ChargeEnd::Paid }, DAY));
    }
    assert_eq!(l.auto_from(DAY), Day::from_date(2027, 1, 1).expect("date"));
    assert_eq!(l.auto_due(DAY), None, "a third charge would pass 25.00");
    assert_eq!(l.auto_due(Day::from_date(2027, 1, 2).expect("date")), Some(units(10)));
}

#[test]
fn auto_one_failed_charge_switches_it_off_and_gives_the_month_its_room_back() {
    let mut l = Ledger::new(usd());
    applied(l.apply(Event::SetAuto { source: src("on"), auto: auto(5, 10, 10), by: Actor::Owner }, DAY));
    applied(l.apply(Event::AutoStart { source: src("c") }, DAY));
    applied(l.apply(Event::AutoEnd { source: src("e"), charge: src("c"), end: ChargeEnd::Failed }, DAY));
    assert!(l.auto().stopped == Some(AutoStop::Failed) && !l.auto().rule.on && l.auto().pending.is_none());
    assert_eq!(l.auto_due(DAY), None);
    applied(l.apply(Event::SetAuto { source: src("on2"), auto: auto(5, 10, 10), by: Actor::Owner }, DAY));
    assert!(l.auto().stopped.is_none());
    assert_eq!(l.auto_due(DAY), Some(units(10)));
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
    let day = || Event::StorageDay { source: src("cache-2026-12-19"), of: DAY, project: "azul".into(), cost: Micros(90_000) };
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
    let l = Ledger::new(usd());
    let s = l.status(DAY);
    assert_eq!(s.account.limit, Limit { monthly: units(5), on: true });
    assert_eq!(s.currency, usd());
    assert!(!s.storage_writable);
}
