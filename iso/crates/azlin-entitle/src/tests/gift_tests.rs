//! Which days of an account can be paid back: those that somebody paid for and that nobody has used. Days of a voucher are not among
//! them, and an order that ends takes its days off the account ([`Event::TakenBack`]).

use super::*;
use crate::LedgerError;

const TODAY: u32 = 1_000;

fn paid(t: &str, days: u32, rest: Rest, id: u64) -> Event {
    of_kind(SourceKind::Token, t, days, rest, id)
}

fn of_kind(kind: SourceKind, t: &str, days: u32, rest: Rest, id: u64) -> Event {
    Event::PeriodGranted {
        account: acct(1),
        tier: tier(t),
        days: Days::new(days),
        rest,
        source: Source { id: eid(id), kind },
    }
}

fn voucher(days: u32, id: u64) -> Event {
    of_kind(SourceKind::Voucher, "P1", days, Rest::DayForDay, id)
}

fn back(days: u32, id: u64) -> Event {
    Event::TakenBack {
        account: acct(1),
        days: Days::new(days),
        source: Source {
            id: eid(id),
            kind: SourceKind::Operator,
        },
    }
}

/// Anna pays for 30 days and types in a voucher for ten. The paid days run first, so after 20 days nine of them can go back (today is
/// used), and in the last ten days none.
#[test]
fn the_days_of_a_voucher_are_never_paid_back() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 30, Rest::DayForDay, 1))
        .unwrap();
    l.apply(day(TODAY), voucher(10, 2)).unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.gifts, Days::new(10));
    assert_eq!(anna.paid_left(day(TODAY)), Days::new(29));
    assert_eq!(anna.paid_left(day(TODAY + 20)), Days::new(9));
    assert_eq!(anna.paid_left(day(TODAY + 30)), Days::new(0));
    assert_eq!(anna.paid_left(day(TODAY + 39)), Days::new(0));
    assert_eq!(anna.paid_left(day(TODAY + 400)), Days::new(0));

    // one day more than there is, and nothing changes
    let much = l.apply(day(TODAY + 20), back(10, 3));
    assert_eq!(much, Err(LedgerError::NotLeft));
    assert_eq!(state(&l, 1), anna);
    let done = l.apply(day(TODAY + 20), back(9, 3)).unwrap();
    let draft = done.draft.unwrap();
    assert_eq!(draft.period_until, Some(day(TODAY + 31)));
    assert_eq!(draft.version, anna.version + 1);
    // the ten days of the voucher are still there, and today
    assert_eq!(state(&l, 1).left(day(TODAY + 20)), Days::new(11));
    assert_eq!(state(&l, 1).paid_left(day(TODAY + 20)), Days::new(0));
}

/// A voucher that was half used, and then a month that is paid for: only the days of the voucher that are left are gifts.
#[test]
fn a_used_voucher_does_not_eat_a_month_that_comes_after_it() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), voucher(30, 1)).unwrap();
    l.apply(day(TODAY + 20), paid("P1", 30, Rest::DayForDay, 2))
        .unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.gifts, Days::new(10));
    assert_eq!(anna.paid_left(day(TODAY + 20)), Days::new(29));
}

/// In a larger plan 40 days are worth nine, and the voucher's part of them stays the voucher's. RED when a change of the plan makes paid
/// days of a gift.
#[test]
fn in_another_plan_a_gift_stays_a_gift() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 30, Rest::DayForDay, 1))
        .unwrap();
    l.apply(day(TODAY), voucher(10, 2)).unwrap();
    let worth = Rest::Worth(Days::new(9));
    l.apply(day(TODAY), paid("B10", 30, worth, 3)).unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.left(day(TODAY)), Days::new(39));
    // 10 of 40 days are a gift, so 2.25 of the nine are, and that is three whole days
    assert_eq!(anna.gifts, Days::new(3));
    assert_eq!(anna.paid_left(day(TODAY)), Days::new(35));
}

/// Anna has no storage, buys a month at noon and wants her money back in the evening. The rest of the first day came on top, and she
/// has used one of her 30 days. RED when the first day costs nothing: then somebody stores every day and pays for none.
#[test]
fn the_rest_of_the_first_day_is_no_day_that_was_paid_for() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 30, Rest::BeginsToday, 1))
        .unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.left(day(TODAY)), Days::new(31));
    assert_eq!(anna.gifts, Days::new(1));
    assert_eq!(anna.paid_left(day(TODAY)), Days::new(29));
    assert_eq!(anna.paid_left(day(TODAY + 12)), Days::new(17));

    // the next month finds days there: today does not come on top once more
    l.apply(day(TODAY + 1), paid("P1", 30, Rest::BeginsToday, 2))
        .unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.left(day(TODAY + 1)), Days::new(60));
    assert_eq!(anna.gifts, Days::new(1));
    // in another plan the days that are left have to be weighed
    let other = l.apply(day(TODAY + 1), paid("B10", 30, Rest::BeginsToday, 3));
    assert_eq!(other, Err(LedgerError::RestNotWeighed));
}

/// The end of an order asked for twice takes its days once.
#[test]
fn an_order_is_taken_back_once() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 60, Rest::DayForDay, 1))
        .unwrap();
    l.apply(day(TODAY + 5), back(30, 2)).unwrap();
    let once = state(&l, 1);
    l.apply(day(TODAY + 6), back(30, 2)).unwrap();
    assert_eq!(state(&l, 1), once);
    assert_eq!(once.period_until, Some(day(TODAY + 30)));
}

#[test]
fn an_account_without_an_end_or_without_a_plan_gives_no_day_back() {
    let book = book();
    let mut l = ledger(&book);
    let nobody = l.apply(day(TODAY), back(1, 1));
    assert_eq!(nobody, Err(LedgerError::UnknownAccount));
    l.apply(day(TODAY), invite(1, "P1", None)).unwrap();
    let endless = l.apply(day(TODAY), back(1, 1));
    assert_eq!(endless, Err(LedgerError::NotLeft));
    // what an operator gave is a gift
    l.apply(day(TODAY), invite(1, "P1", Some(TODAY + 90)))
        .unwrap();
    assert_eq!(state(&l, 1).paid_left(day(TODAY)), Days::new(0));
}

#[test]
fn a_token_takes_no_day_back() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 60, Rest::DayForDay, 1))
        .unwrap();
    let wrong = Event::TakenBack {
        account: acct(1),
        days: Days::new(1),
        source: Source {
            id: eid(2),
            kind: SourceKind::Token,
        },
    };
    let refused = l.apply(day(TODAY), wrong);
    assert_eq!(refused, Err(LedgerError::WrongSourceKind));
    let nothing = l.apply(day(TODAY), back(0, 2));
    assert_eq!(nothing, Err(LedgerError::NoDays));
}

/// A server's clock was set back by a week. RED when the days that were used in that week are there again.
#[test]
fn a_clock_that_goes_back_pays_no_used_day() {
    let book = book();
    let mut l = ledger(&book);
    l.apply(day(TODAY), paid("P1", 30, Rest::DayForDay, 1))
        .unwrap();
    l.apply(day(TODAY + 20), voucher(5, 2)).unwrap();
    let anna = state(&l, 1);
    assert_eq!(anna.paid_left(day(TODAY + 20)), Days::new(9));
    assert_eq!(anna.paid_left(day(TODAY + 13)), Days::new(9));
    let much = l.apply(day(TODAY + 13), back(10, 3));
    assert_eq!(much, Err(LedgerError::NotLeft));
}

/// 2,000 lives of an account in one plan, with paid days, vouchers, ends of orders and time that goes by. Whatever happens in which
/// order: never more days go back than were paid for. RED when a gift is counted as paid, or an end takes a day twice.
#[test]
fn nobody_gets_more_days_paid_back_than_he_paid_for() {
    let book = book();
    for seed in 0..2_000_u64 {
        let mut rng = Rng(seed);
        let mut l = ledger(&book);
        let (mut bought, mut returned) = (0_u32, 0_u32);
        let mut today = TODAY;
        for id in 1..40_u64 {
            let days = rng.between(1, 60);
            match rng.below(4) {
                0 => {
                    let event = paid("P1", days, Rest::DayForDay, id);
                    l.apply(day(today), event).unwrap();
                    bought += days;
                }
                1 => {
                    l.apply(day(today), voucher(days, id)).unwrap();
                }
                2 => {
                    let left = l.state(&acct(1)).unwrap();
                    let left = left.map_or(0, |state| state.paid_left(day(today)).get());
                    if left > 0 {
                        let days = days.min(left);
                        l.apply(day(today), back(days, id)).unwrap();
                        returned += days;
                    }
                }
                _ => today += rng.between(0, 40),
            }
            assert!(
                returned <= bought,
                "seed {seed}, step {id}: {returned} days went back and {bought} were paid for"
            );
            if let Some(state) = l.state(&acct(1)).unwrap() {
                assert!(
                    state.gifts <= state.left(day(TODAY)),
                    "seed {seed}, step {id}: more gifts than days: {state:?}"
                );
            }
        }
    }
}
