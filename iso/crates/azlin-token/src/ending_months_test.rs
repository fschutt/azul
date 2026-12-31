//! An order ends, and its months go back from the account that got them. Months are redeemed through the server's own code, on a real
//! SQLite with the schema files. The question of every test: does somebody get money for days that he keeps, or that somebody else has
//! paid for?

use azlin_proto::rowsig::DriveMacs;
use azlin_regbase::{RegionId, RegionSet};
use serde_json::json;

use super::*;
use crate::drives::pending_tests::T;
use crate::ending::{end, plan, On};
use crate::guards_sqlite_tests::period_token;
use crate::sqlite_db::{master_of_these_tests, sqlite_service, Sqlite};
use crate::tests::ready;
use crate::{paid, Service};

const DAY: i64 = 86_400;
const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";
const MALLORY: &str = "0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d";
/// A month costs 7.20: a cent for each hour.
const PRICE: i64 = 720;

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
}

fn world() -> World {
    let (svc, db) = sqlite_service();
    World { svc, db }
}

impl World {
    /// An order of 100 GB for `months` months that was paid on the day of the tests and has handed out all of them.
    fn order(&self, id: &str, months: i64) {
        let price = PRICE * months;
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, tokens_only, tokens_issued) \
             values('{id}', '100GB', 'card', {months}, {price}, 'approved', {T}, {T}, 'EUR', 1, {months}); \
             insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({T}, '{id}', 'paid', {price}, 'DE')"
        ));
    }

    /// A plan that is paid every month. It was paid `times` times, gives `months` months and has handed out `issued` of them.
    fn plan_paid(&self, id: &str, times: i64, months: i64, issued: i64) {
        self.order(id, 1);
        self.db.exec(&format!(
            "update checkouts set recurring = 1, provider = 'stripe', provider_method = 'card', tokens_only = 1, months = {months}, tokens_issued = {issued} where id = '{id}'"
        ));
        for _ in 1..times {
            self.db.exec(&format!(
                "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({T}, '{id}', 'paid', {PRICE}, 'DE')"
            ));
        }
    }

    /// Puts one month on `account` at `now`; the number that the app keeps.
    fn month(&self, account: &str, now: i64) -> MonthNumber {
        let mut token = period_token(&self.db);
        token["account"] = json!(account);
        let plans = paid::Plans {
            regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
        };
        let answer = ready(paid::redeem(&self.svc, &plans, &token, UnixSecs::new(now)));
        assert_eq!(answer.unwrap_or_else(|refused| refused).status, 200);
        token["nonce"].as_str().unwrap().parse().unwrap()
    }

    fn end(&self, order: &str, on: On<'_>, now: i64) -> Result<Settled, Refused> {
        let held = [master_of_these_tests()];
        ready(end(
            Books {
                biz: &self.svc.dbs.biz,
                accounts: &self.svc.dbs.accounts,
                ctl: &self.svc.dbs.ctl,
            },
            DriveMacs::new(&held, false),
            order,
            on,
            &Default::default(),
            None,
            UnixSecs::new(now),
        ))
    }

    fn plan(&self, order: &str, on: On<'_>, now: i64) -> Result<Settled, Refused> {
        let held = [master_of_these_tests()];
        ready(plan(
            Books {
                biz: &self.svc.dbs.biz,
                accounts: &self.svc.dbs.accounts,
                ctl: &self.svc.dbs.ctl,
            },
            DriveMacs::new(&held, false),
            order,
            on,
            &Default::default(),
            UnixSecs::new(now),
        ))
    }

    /// The days that `account` has from the day of the tests on.
    fn days(&self, account: &str) -> i64 {
        self.number("period_until", account) - T.div_euclid(DAY)
    }

    fn number(&self, column: &str, account: &str) -> i64 {
        let sql = format!("select {column} from paid_accounts where account = '{account}'");
        self.db.column(&sql)[0].as_deref().unwrap().parse().unwrap()
    }
}

/// Anna buys two months, uses them for thirteen days and wants her money back. She pays for thirteen days, and her storage ends tomorrow.
#[test]
fn whoever_gives_a_month_back_pays_for_the_days_that_he_used() {
    let w = world();
    w.order("ck_1", 2);
    let months = [w.month(ANNA, T), w.month(ANNA, T)];
    assert_eq!(w.days(ANNA), 61);
    let now = T + 12 * DAY;
    let shown = w.plan("ck_1", On::Months(&months), now).unwrap();
    assert_eq!(w.days(ANNA), 61, "looking changes nothing");
    let done = w.end("ck_1", On::Months(&months), now).unwrap();
    assert_eq!(shown.due_cents, done.due_cents);
    // today is the 13th day, and the one that came on top on the first day is still there
    assert_eq!((done.back_hours, done.used_hours), (47 * 24, 13 * 24));
    assert_eq!(done.value_cents, 13 * 24);
    assert_eq!(done.due_cents, 2 * PRICE - 13 * 24);
    assert_eq!(w.days(ANNA), 14);
    // the storage gets a new paper, and it is the one that says the new end
    assert_eq!(w.number("version", ANNA), 3);
}

/// Who buys, stores and gives back on the same day, again and again, pays for each of these days. RED when the first day costs nothing.
#[test]
fn an_account_without_time_is_no_place_to_store_for_free() {
    let w = world();
    for round in 0..4 {
        let id = format!("ck_{round}");
        let now = T + round * 15 * DAY;
        w.order(&id, 1);
        let month = [w.month(ANNA, now)];
        let done = w.end(&id, On::Months(&month), now + 20 * 3_600).unwrap();
        assert_eq!(
            (done.used_hours, done.due_cents),
            (24, PRICE - 24),
            "{round}"
        );
    }
}

/// Anna pays every month and has paid six times. She ends it with twenty days left, and gets the money for the days that go off her
/// account. RED when the plan counts as one month: then she loses the days and gets nothing.
#[test]
fn a_plan_that_is_paid_every_month_gives_back_what_is_left_of_the_last_one() {
    let w = world();
    w.plan_paid("ck_1", 6, 6, 6);
    let months: Vec<MonthNumber> = (0..6).map(|_| w.month(ANNA, T)).collect();
    assert_eq!(w.days(ANNA), 181);
    let now = T + 161 * DAY;
    let done = w.end("ck_1", On::Months(&months), now).unwrap();
    // today is used, and one day came on top on the first day
    assert_eq!(done.back_hours, 18 * 24);
    assert_eq!((done.used_hours, done.paid_hours), (162 * 24, 180 * 24));
    assert_eq!(done.due_cents, 18 * 24);
    assert_eq!(w.days(ANNA), 163);
}

/// The plan began with a free month and was paid six times, so it gives seven months. RED when the money that arrived is divided by more
/// months than were paid: then nearly all of it goes back.
#[test]
fn a_plan_counts_the_months_that_were_paid() {
    let w = world();
    w.plan_paid("ck_1", 6, 7, 4);
    let done = w.end("ck_1", On::Nobody, T + 181 * DAY).unwrap();
    assert_eq!(
        (done.used_hours, done.paid_hours),
        (4 * 30 * 24, 6 * 30 * 24)
    );
    assert_eq!(done.due_cents, 2 * PRICE);
}

/// The order gave two months and one was paid. RED when days go off the account and no money goes back for them.
#[test]
fn a_month_that_nobody_paid_for_stays_where_it_is() {
    let w = world();
    w.plan_paid("ck_1", 1, 2, 2);
    let months = [w.month(ANNA, T), w.month(ANNA, T)];
    let done = w.end("ck_1", On::Months(&months), T + 40 * DAY).unwrap();
    assert_eq!((done.back_hours, done.due_cents), (0, 0));
    assert_eq!(w.days(ANNA), 61);
}

/// Mallory pays for a month and puts it on his own account. He names Anna's account number, which everybody knows with whom she
/// shares a folder. RED when an account can be named without the number of a month that is on it.
#[test]
fn a_stranger_cannot_end_the_months_of_anna() {
    let w = world();
    w.order("ck_m", 2);
    let his = w.month(MALLORY, T);
    for _ in 0..12 {
        w.month(ANNA, T);
    }
    let made_up: MonthNumber = "0c".repeat(32).parse().unwrap();
    let refused = w.end("ck_m", On::Months(&[made_up]), T);
    assert!(matches!(refused, Err(Refused::NoMonth)), "{refused:?}");
    assert_eq!(w.days(ANNA), 361);

    // a month that he gave her as a present: she loses that one and no other
    let present = w.month(ANNA, T);
    let two = [his.clone(), present.clone()];
    let refused = w.end("ck_m", On::Months(&two), T);
    assert!(matches!(refused, Err(Refused::TwoAccounts)), "{refused:?}");
    let done = w.end("ck_m", On::Months(&[present]), T).unwrap();
    assert_eq!(done.back_hours, 30 * 24);
    assert_eq!(w.days(ANNA), 361);
    // the month that he kept counts as used
    assert_eq!(done.due_cents, PRICE);
}

/// The same month for two orders: one month goes back, not two. RED when the number of a month counts twice.
#[test]
fn a_month_goes_back_once() {
    let w = world();
    w.order("ck_1", 1);
    w.order("ck_2", 1);
    let month = [w.month(ANNA, T)];
    w.month(ANNA, T);
    assert_eq!(w.days(ANNA), 61);
    w.end("ck_1", On::Months(&month), T).unwrap();
    assert_eq!(w.days(ANNA), 31);
    let refused = w.end("ck_2", On::Months(&month), T);
    assert!(matches!(refused, Err(Refused::MonthGone)), "{refused:?}");
    assert_eq!(w.days(ANNA), 31);
    // asked once more, the first order says what it came to
    let again = w.end("ck_1", On::Months(&month), T + 5 * DAY).unwrap();
    assert_eq!(again.back_hours, 30 * 24);
    assert_eq!(w.days(ANNA), 31);
}

/// The order gave one month, and the customer shows two. RED when he gets the money of one order for the months of another.
#[test]
fn an_order_takes_no_more_months_back_than_it_gave() {
    let w = world();
    w.order("ck_1", 1);
    let months = [w.month(ANNA, T), w.month(ANNA, T)];
    let refused = w.end("ck_1", On::Months(&months), T);
    assert!(
        matches!(refused, Err(Refused::TooManyMonths)),
        "{refused:?}"
    );
    // the same number twice is one month
    let twice = [months[0].clone(), months[0].clone()];
    let done = w.end("ck_1", On::Months(&twice), T).unwrap();
    assert_eq!(done.back_hours, 30 * 24);
    assert_eq!(w.days(ANNA), 31);
}

/// The database fails at each step of the end, or its answer is lost. Run again, the end goes on: the days go off the account once, and
/// the sum stays the same.
#[test]
fn an_end_that_was_cut_goes_on() {
    let steps = [
        "into ended_orders",
        "into issued_months",
        "into entitlement_marks",
        "update paid_accounts",
        "update period_tokens",
        "update ended_orders",
    ];
    for step in steps {
        for lost in [false, true] {
            let w = world();
            w.order("ck_1", 1);
            let month = [w.month(ANNA, T)];
            if lost {
                w.db.lose_answer_once(step);
            } else {
                w.db.drop_request_once(step);
            }
            let cut = w.end("ck_1", On::Months(&month), T + DAY);
            assert!(cut.is_err(), "{step}, lost: {lost}");
            w.db.assert_spent();
            let done = w.end("ck_1", On::Months(&month), T + DAY).unwrap();
            assert_eq!(done.back_hours, 28 * 24, "{step}, lost: {lost}");
            assert_eq!(done.due_cents, 28 * 24, "{step}, lost: {lost}");
            assert_eq!(w.days(ANNA), 3, "{step}, lost: {lost}");
        }
    }
}

/// Somebody can write into the database and gives an account a year. RED when the operator pays it out.
#[test]
fn a_row_that_no_server_of_ours_wrote_pays_nothing_back() {
    let w = world();
    w.order("ck_1", 1);
    let month = [w.month(ANNA, T)];
    w.db.exec("update paid_accounts set period_until = period_until + 365");
    let refused = w.end("ck_1", On::Months(&month), T + 25 * DAY);
    assert!(matches!(refused, Err(Refused::Unverified)), "{refused:?}");
    w.db.exec("update paid_accounts set period_until = period_until - 365, gifts = 9");
    let refused = w.end("ck_1", On::Months(&month), T + 25 * DAY);
    assert!(matches!(refused, Err(Refused::Unverified)), "{refused:?}");
}

/// No table shows whose order it was. RED when a row of the account names the order or its hash, or when the
/// note of the order has something of the account.
#[test]
fn the_account_does_not_show_the_order() {
    let w = world();
    w.order("ck_1", 1);
    let month = [w.month(ANNA, T)];
    w.end("ck_1", On::Months(&month), T).unwrap();
    let ticket = crate::money_seal::ticket("ck_1");
    let row = "select seen || pending || account from paid_accounts";
    let row = w.db.column(row)[0].clone().unwrap();
    assert!(!row.contains(&ticket) && !row.contains("ck_1"), "{row}");
    let note = "select detail || key from entitlement_marks where kind = 'ended'";
    let note = w.db.column(note)[0].clone().unwrap();
    assert!(note.contains(&ticket), "{note}");
    // neither her number nor the day on which her storage ends now
    assert!(!note.contains(ANNA), "{note}");
    assert!(note.contains("\"drive_until\":null"), "{note}");
}

/// An order for two years hands out its last months with the key of a later year, and one in the first days of January with the key of
/// the year before.
#[test]
fn a_month_is_found_with_the_key_of_any_year_it_can_have() {
    let number: MonthNumber = "0c".repeat(32).parse().unwrap();
    let new_year = 1_798_761_600; // 2027-01-01
    for (approved, year) in [(T, 2026), (T, 2028), (new_year, 2026), (new_year, 2029)] {
        let name = spent_name("100GB", year, number.as_str());
        assert!(
            names("100GB", approved, &number).contains(&name),
            "{approved} {year}"
        );
    }
    let other = spent_name("1TB", 2026, number.as_str());
    assert!(!names("100GB", T, &number).contains(&other));
}

#[test]
fn a_number_of_a_month_has_64_digits() {
    let good = "0C".repeat(32);
    let read: MonthNumber = format!(" {good}\n").parse().unwrap();
    assert_eq!(read.as_str(), "0c".repeat(32));
    for bad in ["", "0c", &"0g".repeat(32), &"0c".repeat(33), ANNA] {
        assert_eq!(bad.parse::<MonthNumber>(), Err(NoNumber), "{bad}");
    }
}
