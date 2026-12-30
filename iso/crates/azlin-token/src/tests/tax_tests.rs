use super::*;
use azlin_proto::hrana::Rows;
use azlin_tax::booking::{book_reversal, book_sale, Context, SaleInput};
use azlin_tax::journal::{seal, Kind, GENESIS};
use azlin_tax::Day;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

fn request(ip_country: Option<&str>) -> Request {
    Request {
        method: "POST".into(),
        path: "/v1/checkout".into(),
        query: None,
        headers: ip_country
            .map(|c| vec![("CF-IPCountry".to_string(), c.to_string())])
            .unwrap_or_default(),
        body: Vec::new(),
        client_ip: None,
    }
}

#[test]
fn a_checkout_brings_the_declared_and_the_ip_country_and_nothing_else() {
    let body = json!({"tier": "1TB", "country": "fr", "vat_country": "DE"});
    let e = checkout_evidence(&request(Some("BE")), &body);
    assert_eq!(e.declared, Some(c("FR")), "country wins over vat_country");
    assert_eq!(e.ip, Some(c("BE")));
    assert_eq!(e.instrument, None, "the instrument comes with the payment");
    let region_only = checkout_evidence(&request(None), &json!({"vat_country": "AT"}));
    assert_eq!(region_only.declared, Some(c("AT")));
    assert_eq!(region_only.ip, None);
    for unknown in ["XX", "T1", ""] {
        let e = checkout_evidence(&request(Some(unknown)), &json!({}));
        assert_eq!(e.ip, None, "{unknown:?}");
    }
}

#[test]
fn the_fake_providers_instrument_is_the_test_ibans_country() {
    let iban = json!({"iban": "DE89 3704 0044 0532 0130 00"});
    assert_eq!(mock_instrument(&iban), Some(c("DE")));
    let gb = json!({"iban": "gb82 west 1234 5698 7654 32"});
    assert_eq!(mock_instrument(&gb), Some(c("GB")));
    assert_eq!(mock_instrument(&json!({"card_number": "4242"})), None);
}

fn sale() -> Entry {
    let s = SaleInput {
        day: Day::parse("2026-10-10").expect("a day"),
        kind: Kind::Sale,
        checkout_id: "ck_x".into(),
        event_id: Some(7),
        provider: None,
        method: Some("sepa".into()),
        provider_ref: Some("PM1".into()),
        gross: 4990,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("FR,FR,LT").expect("evidence"),
        business_vat_id: None,
        vat_id_confirmed: None,
        charged: None,
    };
    let ctx = Context {
        oss_since: Day::parse("2026-01-01"),
        totals: Default::default(),
    };
    book_sale(&s, &ctx)
}

#[test]
fn a_journal_row_reads_back_as_the_entry_it_was_written_from() {
    let first = seal(sale(), 1, GENESIS);
    let day = Day::parse("2027-01-05").expect("a day");
    let back = book_reversal(&first, day, 4990, None, None);
    let second = seal(back, 2, &first.hash);
    for e in [first, second] {
        let rows = Rows {
            cols: JOURNAL_COLUMNS.iter().map(|s| s.to_string()).collect(),
            rows: vec![entry_args(&e, 20_736)],
            affected_rows: 0,
            last_insert_rowid: None,
        };
        assert_eq!(rows.rows[0].len(), JOURNAL_COLUMNS.len());
        let read = rows.first().and_then(entry_of).expect("the row parses");
        assert_eq!(read, e);
        assert_eq!(read.compute_hash(), read.hash, "still verifies");
    }
}

#[test]
fn the_order_screen_gets_the_provisional_split() {
    let p = Provisional {
        evidence: Evidence::decode("FR,FR,-").expect("evidence"),
        entry: sale(),
    };
    let v = vat_view(&p);
    assert_eq!(v["country"], "FR");
    assert_eq!(v["scheme"], "oss");
    assert_eq!(v["rate_permille"], 200);
    assert_eq!(v["gross_cents"], 4990);
    assert_eq!(v["vat_cents"], 832);
    assert_eq!(v["net_cents"], 4158);
    assert_eq!(v["rule"], "two_items");
}

#[test]
fn a_year_runs_from_its_first_day_to_the_next_years() {
    assert_eq!(year_bounds(1970), (0, 365));
    assert_eq!(year_bounds(2026), (20_454, 20_819));
}

#[test]
fn a_countrys_setting_overrides_the_launch_default() {
    assert_eq!(policy_from(None, c("CH")), Policy::Sell);
    assert_eq!(
        policy_from(None, c("GB")),
        Policy::Sell,
        "no country is blocked by default"
    );
    assert_eq!(policy_from(Some("sell"), c("GB")), Policy::Sell);
    assert_eq!(policy_from(Some("block"), c("CH")), Policy::Block);
    assert_eq!(policy_from(Some("nonsense"), c("CH")), Policy::Sell);
}

#[test]
fn sanctioned_destinations_stay_blocked_whatever_the_setting() {
    assert_eq!(policy_from(None, c("RU")), Policy::Block);
    assert_eq!(policy_from(Some("sell"), c("BY")), Policy::Block);
    assert_eq!(policy_from(None, c("KP")), Policy::Block);
    // the EU Blocking Statute: no embargo of Iran or Cuba here
    assert_eq!(policy_from(None, c("IR")), Policy::Sell);
    assert_eq!(policy_from(None, c("CU")), Policy::Sell);
}

/// The table a statement of a schema file is about: the one a `create table` makes, the one an index or a trigger is `on`.
fn table_of_statement(stmt: &str) -> Option<String> {
    if let Some(t) = azlin_proto::hrana::table_of(stmt) {
        return Some(t);
    }
    let words: Vec<&str> = stmt.split_whitespace().collect();
    let on = words.iter().position(|w| w.eq_ignore_ascii_case("on"))?;
    Some(words.get(on + 1)?.split('(').next()?.to_string())
}

/// The statements of `biz.sql` that belong to the five tax tables (the tables, their indexes and their triggers).
fn tax_statements() -> Vec<String> {
    const TAX: [&str; 5] = [
        "tax_evidence",
        "tax_journal",
        "tax_filings",
        "tax_settings",
        "books_journal",
    ];
    azlin_proto::hrana::split_sql(azlin_proto::schema::BIZ)
        .into_iter()
        .filter(|s| table_of_statement(s).is_some_and(|t| TAX.contains(&t.as_str())))
        .collect()
}

#[test]
fn the_tax_schema_splits_into_whole_statements_with_its_triggers_intact() {
    let stmts = tax_statements();
    let created = |what: &str| stmts.iter().filter(|s| s.starts_with(what)).count();
    // the sales' tables and the books' journal
    assert_eq!(created("create table if not exists"), 5);
    // six triggers: the two append-only ones of tax_journal and of books_journal, and the two of
    // tax_filings (kept for 10 years; a recorded filing is only ever filled in, a multi-line one
    // with `;` inside its body - bde960f7b), five indexes (tax_filings_once came with it)
    assert_eq!(created("create trigger if not exists"), 6);
    assert_eq!(stmts.len(), 5 + 6 + 5, "and five indexes");
    // the same count from the file's own lines, which no splitter is in: a trigger cut at the `;`
    // inside its body leaves pieces that start no line with `create`
    // (over the whole of biz.sql: the tax tables share the file with the payer side's)
    let biz = azlin_proto::schema::BIZ;
    let starts = biz.lines().filter(|l| l.starts_with("create ")).count();
    assert_eq!(
        azlin_proto::hrana::split_sql(biz).len(),
        starts,
        "every statement is one `create`: none is cut"
    );
    for s in stmts.iter().filter(|s| s.starts_with("create trigger")) {
        assert!(s.ends_with("end"), "{s}");
        assert!(s.contains("raise(abort"), "{s}");
    }
    let journal = stmts
        .iter()
        .find(|s| s.contains("tax_journal ("))
        .expect("the journal");
    for column in JOURNAL_COLUMNS {
        assert!(journal.contains(&format!("{column} ")), "{column}");
    }
}

// ---- the journal on Turso's SQL --------------------------------------------------------------

use crate::drives::pending_tests::{body_of, call};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::ready;

/// One payment event: its `payment_events` row and, in another currency, its `payment_fx` row.
#[derive(Clone, Debug)]
struct Paid {
    id: i64,
    day: &'static str,
    kind: &'static str,
    checkout: &'static str,
    /// The amount in the charged currency.
    charged: i64,
    /// The provider's id of what the event is about (a period's payment, a refund).
    provider_ref: Option<&'static str>,
    /// The charged currency when it is not the euro (`payment_fx.currency`).
    currency: Option<&'static str>,
    /// The euros its provider settled it for, once known (`payment_fx.eur_cents`).
    eur: Option<i64>,
}

/// A payment event in euros.
fn paid(
    id: i64,
    day: &'static str,
    kind: &'static str,
    checkout: &'static str,
    charged: i64,
) -> Paid {
    Paid {
        id,
        day,
        kind,
        checkout,
        charged,
        provider_ref: None,
        currency: None,
        eur: None,
    }
}

/// An event's day, as `payment_events.at` holds it.
fn day_of(p: &Paid) -> i64 {
    Day::parse(p.day).expect("a day").unix()
}

/// The token server's database as [`post`] meets it: a real SQLite with the schema files
/// (`tests/sqlite_db.rs`), where the journal's queries run as written - the events' cursor, the
/// joins, the totals' four arguments, the ledger a reversal is capped by. TESTREVIEW27
/// tax_tests.rs:472: the `Books` fake before it re-implemented each query by the words of its
/// SQL, the very clauses the fixes changed, and ignored the totals' third argument.
struct Journal {
    svc: crate::Service<Sqlite>,
    db: Sqlite,
}

impl Journal {
    fn new() -> Journal {
        let (svc, db) = sqlite_service();
        Journal { svc, db }
    }

    /// Checkout `id` of the 1 TB tier for `months` at Stripe, its payer declaring `declared`
    /// and ordering from `ip` (its evidence rows).
    fn checkout(&self, id: &str, months: i64, declared: &str, ip: &str) {
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider) values('{id}', '1TB', 'card', {months}, 0, 'approved', 0, 'EUR', 'stripe')"
        ));
        for (item, country) in [("declared", declared), ("ip", ip)] {
            self.db.exec(&format!(
                "insert into tax_evidence(checkout_id, item, country, day) values('{id}', '{item}', '{country}', 0)"
            ));
        }
    }

    fn setting(&self, key: &str, value: &str) {
        self.db.exec(&format!(
            "insert into tax_settings(key, value, day) values('{key}', '{value}', 0)"
        ));
    }

    /// `p` as the payment side records it: its `payment_events` row under its id and, in another
    /// currency, its `payment_fx` row (with its euros when known, settled on its own day).
    fn record(&self, p: Paid) {
        let text = |v: Option<&str>| v.map_or_else(|| "null".to_string(), |s| format!("'{s}'"));
        self.db.exec(&format!(
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values({}, {}, '{}', '{}', {}, {})",
            p.id,
            day_of(&p),
            p.checkout,
            p.kind,
            p.charged,
            text(p.provider_ref)
        ));
        if let Some(currency) = p.currency {
            let eur = p.eur.map_or_else(|| "null".to_string(), |e| e.to_string());
            let settled = p
                .eur
                .map_or_else(|| "null".to_string(), |_| day_of(&p).to_string());
            self.db.exec(&format!(
                "insert into payment_fx(event_id, currency, charged_cents, eur_cents, settled_day) values({}, '{currency}', {}, {eur}, {settled})",
                p.id, p.charged
            ));
        }
    }

    fn record_all(&self, events: Vec<Paid>) {
        for p in events {
            self.record(p);
        }
    }

    /// The euros of event `id` became known on `day` (`providers::routes` settlement).
    fn settle(&self, id: i64, eur: i64, day: &str) {
        let at = Day::parse(day).expect("a day").unix();
        self.db.exec(&format!(
            "update payment_fx set eur_cents = {eur}, settled_day = {at} where event_id = {id}"
        ));
    }

    /// [`post`] on `day`: the number of entries it booked.
    fn post_on(&self, day: &str) -> usize {
        let now = Day::parse(day).expect("a day").unix();
        ready(post(&self.svc.db, &Trust::Anything, now)).expect("posted")
    }

    /// The journal as entries, in order.
    fn entries(&self) -> Vec<Entry> {
        let sql = "select * from tax_journal order by seq";
        let rows = ready(self.svc.db.query(sql, vec![])).expect("the journal reads");
        rows.iter()
            .map(|r| entry_of(r).expect("a journal row parses"))
            .collect()
    }

    /// The event each journal entry books, in the journal's order.
    fn booked_events(&self) -> Vec<i64> {
        self.entries().iter().filter_map(|e| e.event_id).collect()
    }

    /// The sum of every entry's gross: what the books hold as sold.
    fn sold(&self) -> i64 {
        self.entries().iter().map(|e| e.gross).sum()
    }
}

#[test]
fn a_payment_in_another_currency_is_booked_at_its_settled_euros_and_waits_until_they_are_known() {
    let j = Journal::new();
    j.checkout("ck_pl", 12, "PL", "PL");
    j.checkout("ck_ch", 12, "CH", "CH");
    j.checkout("ck_de", 12, "DE", "DE");
    j.record_all(vec![
        Paid {
            currency: Some("PLN"),
            ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
        },
        Paid {
            currency: Some("CHF"),
            eur: Some(5_994),
            ..paid(2, "2026-10-20", "paid", "ck_ch", 5_590)
        },
        paid(3, "2026-10-20", "paid", "ck_de", 4_990),
    ]);
    assert_eq!(
        j.post_on("2026-10-21"),
        2,
        "the zloty payment waits for its euros"
    );
    let e = j.entries();
    assert_eq!(e[0].checkout_id, "ck_ch");
    assert_eq!(e[0].gross, 5_994, "the euros the provider settled");
    assert_eq!(
        e[0].charged
            .as_ref()
            .map(|c| (c.currency.as_str(), c.gross)),
        Some(("CHF", 5_590))
    );
    assert_eq!(e[1].checkout_id, "ck_de");
    assert_eq!(e[1].gross, 4_990);
    assert_eq!(e[1].charged, None, "a euro sale has no other currency");
    // the books name the provider that took the money (DATEV's clearing account)
    assert_eq!(e[1].provider.as_deref(), Some("stripe"));
}

#[test]
fn a_refund_in_francs_without_its_euros_mirrors_its_sale_in_proportion() {
    let j = Journal::new();
    j.checkout("ck_ch", 12, "CH", "CH");
    j.record_all(vec![
        Paid {
            currency: Some("CHF"),
            eur: Some(5_994),
            ..paid(1, "2026-10-10", "paid", "ck_ch", 5_590)
        },
        Paid {
            currency: Some("CHF"),
            ..paid(5, "2026-10-20", "refund", "ck_ch", 2_000)
        },
    ]);
    assert_eq!(j.post_on("2026-10-21"), 2);
    let back = &j.entries()[1];
    assert_eq!(back.kind, Kind::Reversal);
    // 5994 x 2000 / 5590 = 2144.54 euros of the sale's own
    assert_eq!(back.gross, -2_145);
    assert_eq!(
        back.charged
            .as_ref()
            .map(|c| (c.currency.as_str(), c.gross)),
        Some(("CHF", -2_000))
    );
}

#[test]
fn a_sale_whose_euros_arrive_after_a_later_event_was_booked_is_booked() {
    let j = Journal::new();
    j.checkout("ck_pl", 12, "PL", "PL");
    j.checkout("ck_de", 12, "DE", "DE");
    j.record_all(vec![
        Paid {
            currency: Some("PLN"),
            ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
        },
        paid(2, "2026-10-20", "paid", "ck_de", 4_990),
        Paid {
            currency: Some("PLN"),
            ..paid(3, "2026-10-21", "refund", "ck_pl", 26_199)
        },
    ]);
    // the zloty sale waits for its euros, its refund with it; the euro sale after it is booked
    assert_eq!(j.post_on("2026-10-22"), 1);
    assert_eq!(j.booked_events(), vec![2]);
    // its euros arrive after the euro sale was booked (providers::routes settlement): the run's
    // cursor stayed before it, so the next run books it
    j.settle(1, 6_150, "2026-10-23");
    assert_eq!(
        j.post_on("2026-10-23"),
        2,
        "the sale and the refund that waited for it are booked"
    );
    assert_eq!(j.booked_events(), vec![2, 1, 3]);
    let e = j.entries();
    assert_eq!(e[1].kind, Kind::Sale);
    assert_eq!(e[1].gross, 6_150, "at the euros the provider settled");
    assert_eq!(
        e[1].charged
            .as_ref()
            .map(|c| (c.currency.as_str(), c.gross)),
        Some(("PLN", 26_199))
    );
    assert_eq!(e[2].kind, Kind::Reversal);
    assert_eq!(e[2].gross, -6_150, "the whole sale back");
    // and nothing is booked twice
    assert_eq!(j.post_on("2026-10-24"), 0);
    assert_eq!(j.booked_events(), vec![2, 1, 3]);
}

/// TESTREVIEW27 (purchase.rs:153, out of order): a refund recorded before its sale (its webhook
/// ahead of the payment's, `payments::late_sale`) waits for the sale and is booked right after
/// it, taking all of it back. Before, the run skipped the refund for its unbooked sale, booked the
/// sale, and its cursor passed the refund for good: the books kept a sale whose money went back.
#[test]
fn a_refund_recorded_before_its_sale_is_booked_right_after_it() {
    let j = Journal::new();
    j.checkout("ck_de", 12, "DE", "DE");
    j.record_all(vec![
        Paid {
            provider_ref: Some("re_1"),
            ..paid(1, "2026-10-20", "refund", "ck_de", 4_990)
        },
        paid(2, "2026-10-20", "paid", "ck_de", 4_990),
    ]);
    assert_eq!(j.post_on("2026-10-21"), 2);
    assert_eq!(j.booked_events(), vec![2, 1], "the sale, then its refund");
    let e = j.entries();
    assert_eq!((e[0].kind, e[1].kind), (Kind::Sale, Kind::Reversal));
    assert_eq!(e[0].gross, 4_990);
    assert_eq!(e[1].gross, -4_990, "the whole sale back");
    assert_eq!(e[1].vat, -e[0].vat);
    assert_eq!(e[1].seq, e[0].seq + 1, "chained after it");
    assert_eq!(j.post_on("2026-10-22"), 0, "nothing twice");
}

/// A monthly plan in France under the OSS: checkout `ck_m`, a sale every month.
fn french_plan() -> Journal {
    let j = Journal::new();
    j.checkout("ck_m", 1, "FR", "FR");
    j.setting(OSS_SINCE, "2021-07-01");
    j
}

#[test]
fn a_reversal_mirrors_the_payment_it_reverses_not_the_newest() {
    let j = french_plan();
    j.record_all(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(1, "2026-09-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            ..paid(2, "2026-10-05", "paid", "ck_m", 599)
        },
        // September's debit comes back after October's was booked
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(3, "2026-10-12", "sepa_return", "ck_m", 599)
        },
    ]);
    assert_eq!(j.post_on("2026-10-13"), 3);
    let e = j.entries();
    assert_eq!(
        (e[0].quarter, e[1].quarter),
        (Quarter::new(2026, 3), Quarter::new(2026, 4))
    );
    assert_eq!(e[0].scheme, Scheme::Oss);
    let back = &e[2];
    assert_eq!(back.kind, Kind::Reversal);
    assert_eq!(back.gross, -599);
    assert_eq!(
        back.corrects_period,
        Some(Quarter::new(2026, 3)),
        "September's OSS sale is corrected in its own quarter"
    );
    assert_eq!(back.provider_ref.as_deref(), Some("PM_SEP"));
}

/// TESTREVIEW27 (tax_tests.rs:922): a refund naming no payment mirrors the newest sale before it
/// by its event - also when a later month's sale is the journal's newest by the time it is
/// booked. A zloty sale of another checkout waits for its euros and holds every run's cursor
/// before it, so a refund recorded between September and October is read by a run after both
/// were booked: it takes September back (its quarter, its reference), not October. Before (the
/// test booked the refund before October existed), taking the checkout's newest sale passed too.
#[test]
fn a_reversal_naming_no_payment_mirrors_the_newest_sale_before_it() {
    let j = french_plan();
    j.checkout("ck_pl", 12, "PL", "PL");
    j.record_all(vec![
        Paid {
            currency: Some("PLN"),
            ..paid(1, "2026-09-01", "paid", "ck_pl", 26_199)
        },
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(2, "2026-09-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            ..paid(4, "2026-10-05", "paid", "ck_m", 599)
        },
    ]);
    assert_eq!(j.post_on("2026-10-06"), 2, "September and October");
    j.record(paid(3, "2026-09-20", "refund", "ck_m", 599));
    assert_eq!(
        j.post_on("2026-10-07"),
        1,
        "the refund, below the newest event"
    );
    let back = &j.entries()[2];
    assert_eq!(back.kind, Kind::Reversal);
    assert_eq!(back.event_id, Some(3));
    assert_eq!(
        back.provider_ref.as_deref(),
        Some("PM_SEP"),
        "September's, not the journal's newest"
    );
    assert_eq!(back.quarter, Quarter::new(2026, 3));
    assert_eq!(
        back.corrects_period, None,
        "the September sale it reverses is of its own quarter"
    );
}

/// A refund naming no payment whose sale before it waits for its euros waits with it, though a
/// later month is booked meanwhile: a zloty plan's September is not settled yet when its refund
/// and October's payment (settled) arrive. The first run books October alone; once September's
/// euros are known the refund takes September back, at September's euros - never October, the
/// only sale the journal held when the refund was first read.
#[test]
fn a_refund_whose_month_waits_for_its_euros_waits_though_a_later_month_is_booked() {
    let j = Journal::new();
    j.checkout("ck_m", 1, "PL", "PL");
    j.setting(OSS_SINCE, "2021-07-01");
    j.record_all(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            currency: Some("PLN"),
            ..paid(1, "2026-09-05", "paid", "ck_m", 2_600)
        },
        Paid {
            currency: Some("PLN"),
            ..paid(2, "2026-09-20", "refund", "ck_m", 2_600)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            currency: Some("PLN"),
            eur: Some(610),
            ..paid(3, "2026-10-05", "paid", "ck_m", 2_600)
        },
    ]);
    assert_eq!(
        j.post_on("2026-10-06"),
        1,
        "October alone: the refund waits for September"
    );
    assert_eq!(j.booked_events(), vec![3]);
    j.settle(1, 615, "2026-10-07");
    assert_eq!(j.post_on("2026-10-08"), 2);
    assert_eq!(j.booked_events(), vec![3, 1, 2]);
    let back = &j.entries()[2];
    assert_eq!(back.kind, Kind::Reversal);
    assert_eq!(back.provider_ref.as_deref(), Some("PM_SEP"), "September's");
    assert_eq!(back.gross, -615, "September's euros, not October's");
    assert_eq!(
        back.charged
            .as_ref()
            .map(|c| (c.currency.as_str(), c.gross)),
        Some(("PLN", -2_600))
    );
    assert_eq!(j.sold(), 610, "October stays sold");
}

/// A zloty plan's September is booked; October's payment waits for its euros when its bank
/// returns it (`sepa_return` naming October's payment). TESTREVIEW27 report 5 (tax.rs:794):
/// `Ledger::pick_sure` found no booked sale of that name and fell back to the newest booked sale
/// before it - September - so the return took September back at September's euros in its
/// quarter, and once October was booked it stayed sold: the books held October's 6.10 as sold
/// and September's 6.15 as taken back. The return waits for its own month.
#[test]
fn a_reversal_whose_month_waits_for_its_euros_waits_though_an_earlier_month_is_booked() {
    let j = Journal::new();
    j.checkout("ck_m", 1, "PL", "PL");
    j.setting(OSS_SINCE, "2021-07-01");
    j.record_all(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            currency: Some("PLN"),
            eur: Some(615),
            ..paid(1, "2026-09-05", "paid", "ck_m", 2_600)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            currency: Some("PLN"),
            ..paid(2, "2026-10-05", "paid", "ck_m", 2_600)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            currency: Some("PLN"),
            ..paid(3, "2026-10-12", "sepa_return", "ck_m", 2_600)
        },
    ]);
    assert_eq!(
        j.post_on("2026-10-13"),
        1,
        "September alone: October's return waits for October"
    );
    assert_eq!(j.booked_events(), vec![1]);
    j.settle(2, 610, "2026-10-14");
    assert_eq!(j.post_on("2026-10-15"), 2);
    assert_eq!(j.booked_events(), vec![1, 2, 3]);
    let back = &j.entries()[2];
    assert_eq!(back.kind, Kind::Reversal);
    assert_eq!(back.provider_ref.as_deref(), Some("PM_OCT"));
    assert_eq!(back.gross, -610, "October's euros, not September's");
    assert_eq!(back.quarter, Quarter::new(2026, 4));
    assert_eq!(
        back.corrects_period, None,
        "October is of the return's own quarter"
    );
    assert_eq!(j.sold(), 615, "September stays sold");
}

/// The same with a refund naming no payment, recorded after October's payment that waits for its
/// euros: by the rule it is booked by (the newest sale before it with something left) it takes
/// October back, so it waits for October rather than taking the booked September back.
#[test]
fn a_refund_naming_no_month_waits_for_the_newer_month_that_waits_for_its_euros() {
    let j = Journal::new();
    j.checkout("ck_m", 1, "PL", "PL");
    j.setting(OSS_SINCE, "2021-07-01");
    j.record_all(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            currency: Some("PLN"),
            eur: Some(615),
            ..paid(1, "2026-09-05", "paid", "ck_m", 2_600)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            currency: Some("PLN"),
            ..paid(2, "2026-10-05", "paid", "ck_m", 2_600)
        },
        Paid {
            currency: Some("PLN"),
            ..paid(3, "2026-10-12", "refund", "ck_m", 2_600)
        },
    ]);
    assert_eq!(j.post_on("2026-10-13"), 1, "September alone");
    j.settle(2, 610, "2026-10-14");
    assert_eq!(j.post_on("2026-10-15"), 2);
    assert_eq!(j.booked_events(), vec![1, 2, 3]);
    let back = &j.entries()[2];
    assert_eq!(back.provider_ref.as_deref(), Some("PM_OCT"), "October's");
    assert_eq!(back.gross, -610);
    assert_eq!(j.sold(), 615, "September stays sold");
}

#[test]
fn a_refund_then_a_chargeback_reverse_at_most_the_sale_in_total() {
    let j = french_plan();
    j.record_all(vec![
        paid(1, "2026-10-05", "paid", "ck_m", 4_990),
        paid(2, "2026-10-08", "refund", "ck_m", 3_000),
        // the payer's bank takes the whole payment back after the refund
        paid(3, "2026-10-20", "chargeback", "ck_m", 4_990),
        // and a chargeback naming no provider id recorded twice
        paid(4, "2026-10-20", "chargeback", "ck_m", 4_990),
    ]);
    assert_eq!(j.post_on("2026-10-21"), 4);
    let e = j.entries();
    let back: Vec<i64> = e.iter().skip(1).map(|e| e.gross).collect();
    assert_eq!(
        back,
        vec![-3_000, -1_990, 0],
        "the books never take back more than was sold"
    );
    assert_eq!(j.sold(), 0);
    assert_eq!(
        j.booked_events(),
        vec![1, 2, 3, 4],
        "each event booked once"
    );
}

/// TESTREVIEW27 (tax_tests.rs:946, a bug): a monthly plan's September is reversed twice - its
/// SEPA debit returned, then charged back by the payer's bank. It is taken back once: the
/// second reversal is booked at zero and October stays sold. October's own refund later takes
/// October back whole. Before, the cap was the checkout's reversals beyond its other sales:
/// September's second reversal booked -5.99 again (October's money, at September's quarter) and
/// October's real refund was then booked at zero.
#[test]
fn a_plans_month_reversed_twice_takes_back_that_month_once() {
    let j = french_plan();
    j.record_all(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(1, "2026-09-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("PM_OCT"),
            ..paid(2, "2026-10-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(3, "2026-10-12", "sepa_return", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(4, "2026-10-20", "chargeback", "ck_m", 599)
        },
    ]);
    assert_eq!(j.post_on("2026-10-21"), 4);
    let e = j.entries();
    assert_eq!(
        (e[2].gross, e[2].corrects_period),
        (-599, Some(Quarter::new(2026, 3))),
        "September back, in its own quarter"
    );
    assert_eq!(e[3].gross, 0, "September is all back already");
    assert_eq!(e[3].vat, 0);
    assert_eq!(j.sold(), 599, "October stays sold");
    // October's refund, booked by a later run: the ledger it is capped by is the journal's
    j.record(Paid {
        provider_ref: Some("PM_OCT"),
        ..paid(5, "2026-10-25", "refund", "ck_m", 599)
    });
    assert_eq!(j.post_on("2026-10-26"), 1);
    let e = j.entries();
    assert_eq!(e[4].gross, -599, "October back whole");
    assert_eq!(e[4].provider_ref.as_deref(), Some("PM_OCT"));
    assert_eq!(e[4].corrects_period, None, "October's own quarter");
    assert_eq!(j.sold(), 0);
    assert_eq!(j.booked_events(), vec![1, 2, 3, 4, 5]);
}

/// The same per sale, for reversals naming no month (a card refund names its own id): each takes
/// back the newest month before it that is still sold, so two refunds of a two-month plan take
/// back October and then September - September's in its own quarter - and a third finds nothing
/// left. Before, both took October (the newest), September was never corrected in its quarter.
#[test]
fn refunds_naming_no_month_take_back_the_months_still_sold() {
    let j = french_plan();
    j.record_all(vec![
        Paid {
            provider_ref: Some("in_sep"),
            ..paid(1, "2026-09-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("in_oct"),
            ..paid(2, "2026-10-05", "paid", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("re_1"),
            ..paid(3, "2026-10-10", "refund", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("re_2"),
            ..paid(4, "2026-10-11", "refund", "ck_m", 599)
        },
        Paid {
            provider_ref: Some("re_3"),
            ..paid(5, "2026-10-12", "refund", "ck_m", 599)
        },
    ]);
    assert_eq!(j.post_on("2026-10-13"), 5);
    let e = j.entries();
    let back: Vec<(i64, Option<Quarter>)> = e[2..]
        .iter()
        .map(|e| (e.gross, e.corrects_period))
        .collect();
    assert_eq!(
        back,
        vec![(-599, None), (-599, Some(Quarter::new(2026, 3))), (0, None)],
        "October, then September in its quarter, then nothing left (at zero, on October)"
    );
    assert_eq!(j.sold(), 0);
    // each refund names its own id in the books
    let refs: Vec<_> = e[2..].iter().map(|e| e.provider_ref.clone()).collect();
    assert_eq!(
        refs,
        vec![
            Some("re_1".into()),
            Some("re_2".into()),
            Some("re_3".into())
        ]
    );
}

#[test]
fn a_reversal_in_another_currency_takes_back_at_most_what_is_left_in_both() {
    let j = french_plan();
    j.record_all(vec![
        Paid {
            currency: Some("CHF"),
            eur: Some(5_994),
            ..paid(1, "2026-10-05", "paid", "ck_m", 5_590)
        },
        Paid {
            currency: Some("CHF"),
            ..paid(2, "2026-10-08", "refund", "ck_m", 2_000)
        },
        Paid {
            currency: Some("CHF"),
            ..paid(3, "2026-10-20", "chargeback", "ck_m", 5_590)
        },
    ]);
    assert_eq!(j.post_on("2026-10-21"), 3);
    let e = j.entries();
    let charged = |e: &Entry| e.charged.as_ref().map_or(0, |c| c.gross);
    assert_eq!((e[1].gross, charged(&e[1])), (-2_145, -2_000));
    assert_eq!(
        (e[2].gross, charged(&e[2])),
        (-3_849, -3_590),
        "what is left of the sale, in euros and in francs"
    );
}

/// A zloty sale whose euros became known five days after it, and a euro sale, booked.
fn receipts() -> Journal {
    let j = Journal::new();
    j.checkout("ck_pl", 12, "PL", "PL");
    j.checkout("ck_de", 12, "DE", "DE");
    j.record_all(vec![
        Paid {
            currency: Some("PLN"),
            ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
        },
        paid(2, "2026-10-20", "paid", "ck_de", 4_990),
    ]);
    j.settle(1, 6_150, "2026-10-25");
    assert_eq!(j.post_on("2026-10-26"), 2);
    j
}

/// TESTREVIEW27 (tax_tests.rs:1000): the receipt names what the payer was charged, and for a sale
/// in another currency the euros the books hold for it, the day they became known (the
/// settlement's, not the sale's) and the provider they came from.
#[test]
fn a_receipt_names_what_was_charged() {
    let j = receipts();
    let db = &j.svc.db;
    let pl = ready(receipt(db, "ck_pl"))
        .expect("the journal reads")
        .expect("the sale is booked");
    assert_eq!(pl["currency"], "PLN", "{pl}");
    assert_eq!(
        pl["gross_cents"], 26_199,
        "what the payer was charged: {pl}"
    );
    assert_eq!(pl["kind"], "small_amount_invoice");
    // it reads as the contract's receipt
    let wire: azlin_contract::ReceiptWire = serde_json::from_value(pl).expect("a contract receipt");
    assert_eq!((wire.currency.as_str(), wire.gross_cents), ("PLN", 26_199));
    // the euros the books hold for it, from the same booking, and the day they became known
    let eur = wire.eur.expect("a sale in zloty names its euros");
    let booked = j
        .entries()
        .iter()
        .find(|e| e.checkout_id == "ck_pl")
        .map(|e| e.gross)
        .expect("the booking");
    assert_eq!((eur.cents, booked), (6_150, 6_150), "the booked euros");
    assert_eq!(
        eur.rate_day, "2026-10-25",
        "the day the provider settled it"
    );
    assert_eq!(eur.rate_source, "stripe", "the provider that settled it");
    let de = ready(receipt(db, "ck_de")).unwrap().expect("booked");
    assert_eq!(
        (de["currency"].as_str(), de["gross_cents"].as_i64()),
        (Some("EUR"), Some(4_990))
    );
    let de_wire: azlin_contract::ReceiptWire = serde_json::from_value(de).expect("a receipt");
    assert_eq!(de_wire.eur, None, "a euro sale names no other euros");
    assert_eq!(
        ready(receipt(db, "ck_none")).unwrap(),
        None,
        "no sale, no receipt"
    );
    // a database that fails is an error, never "no receipt"
    j.db.fail_once("from tax_journal where checkout_id");
    assert!(ready(receipt(db, "ck_pl")).is_err());
}

/// TESTREVIEW27 (tax_tests.rs:1000): `GET /v1/checkout/{id}` carries the receipt, and a journal
/// that does not answer is a 503 for the app to poll again - never an answer without its receipt.
#[test]
fn the_checkout_answer_carries_its_receipt_and_a_failing_journal_is_a_503() {
    let j = receipts();
    let r = ready(j.svc.handle(call("GET", "/v1/checkout/ck_pl", ""), 0));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let body = body_of(&r);
    assert_eq!(body["receipt"]["currency"], "PLN", "{body}");
    assert_eq!(body["receipt"]["eur"]["rate_day"], "2026-10-25", "{body}");
    j.db.fail_once("from tax_journal where checkout_id");
    let r = ready(j.svc.handle(call("GET", "/v1/checkout/ck_pl", ""), 0));
    assert_eq!(r.status, 503, "{}", body_of(&r));
}

/// A French consumer's card payments under checkout `ck_fr`, before any OSS registration: what
/// the EUR 10,000 threshold decides (PRICES.md §18).
fn french_consumer(events: Vec<Paid>) -> Journal {
    let j = Journal::new();
    j.checkout("ck_fr", 12, "FR", "FR");
    j.record_all(events);
    j
}

/// Each entry's scheme and rate, in the journal's order.
fn schemes(j: &Journal) -> Vec<(Scheme, u32)> {
    j.entries()
        .iter()
        .map(|e| (e.scheme, e.rate_permille))
        .collect()
}

#[test]
fn a_run_whose_sales_cross_eur_10000_books_the_crossing_sale_through_the_oss() {
    // nets at German VAT: 5,000 + 4,000 = 9,000 under the line; the third sale's 2,000 crosses
    // it; the fourth is in a new year whose previous year is over it. All in one run.
    let j = french_consumer(vec![
        paid(1, "2026-12-01", "paid", "ck_fr", 595_000),
        paid(2, "2026-12-02", "paid", "ck_fr", 476_000),
        paid(3, "2026-12-03", "paid", "ck_fr", 238_000),
        paid(4, "2027-01-02", "paid", "ck_fr", 11_900),
    ]);
    assert_eq!(j.post_on("2027-01-03"), 4);
    assert_eq!(
        schemes(&j),
        vec![
            (Scheme::Domestic, 190),
            (Scheme::Domestic, 190),
            (Scheme::Oss, 200),
            (Scheme::Oss, 200),
        ],
        "the crossing sale and every one after it through the OSS at the French rate"
    );
    let e = j.entries();
    assert_eq!(e[0].net + e[1].net, 900_000);
    assert!(e.iter().all(|e| e.country == c("FR")));
}

#[test]
fn a_new_years_sales_count_last_years_total_as_last_years() {
    // last year 9,000 net: under the line. This year's first 2,000 is home-taxed: the year
    // before counts against "previous", never as this year's (which would cross 10,000). Once
    // with both sales in one run, once with last year's booked by an earlier run.
    for earlier_run in [false, true] {
        let j = french_consumer(vec![paid(1, "2026-12-30", "paid", "ck_fr", 1_071_000)]);
        let mut booked = 0;
        if earlier_run {
            booked += j.post_on("2026-12-31");
        }
        j.record(paid(2, "2027-01-02", "paid", "ck_fr", 238_000));
        booked += j.post_on("2027-01-03");
        assert_eq!(booked, 2, "earlier run: {earlier_run}");
        assert_eq!(
            schemes(&j),
            vec![(Scheme::Domestic, 190), (Scheme::Domestic, 190)],
            "earlier run: {earlier_run}"
        );
    }
    // a sale of 11,000 net crosses the line itself; the next year sees it as previous and
    // its first sale goes through the OSS at once
    let j = french_consumer(vec![paid(1, "2026-11-30", "paid", "ck_fr", 1_309_000)]);
    assert_eq!(j.post_on("2026-12-01"), 1);
    j.record(paid(2, "2027-01-02", "paid", "ck_fr", 11_900));
    assert_eq!(j.post_on("2027-01-03"), 1);
    assert_eq!(schemes(&j), vec![(Scheme::Oss, 200), (Scheme::Oss, 200)]);
}

/// TESTREVIEW27 (tax_tests.rs:472): the thresholds' totals as the journal's SQL sums them, with
/// its four arguments bound - last year from its first day to this year's, this year from its
/// first day to the next's. A year's sales are never counted in another year's place, and a sale
/// two years back in neither.
#[test]
fn the_totals_bind_last_year_and_this_year() {
    let j = french_consumer(vec![
        // nets at German VAT: 200, 1,000 and 500 euros
        paid(1, "2025-05-01", "paid", "ck_fr", 23_800),
        paid(2, "2026-06-01", "paid", "ck_fr", 119_000),
        paid(3, "2027-02-01", "paid", "ck_fr", 59_500),
        // a German consumer's sale counts in neither (no cross-border supply)
        paid(4, "2027-02-02", "paid", "ck_de", 59_500),
    ]);
    j.checkout("ck_de", 12, "DE", "DE");
    assert_eq!(j.post_on("2027-02-03"), 4);
    let totals = |day: &str| {
        let day = Day::parse(day).expect("a day");
        ready(context(&j.svc.db, &Settings::default(), day))
            .expect("the totals")
            .totals
    };
    let in_2027 = totals("2027-03-01");
    assert_eq!(
        (in_2027.previous, in_2027.current),
        (100_000, 50_000),
        "2026 as last year, 2027 as this year"
    );
    let in_2026 = totals("2026-07-01");
    assert_eq!((in_2026.previous, in_2026.current), (20_000, 100_000));
    let in_2028 = totals("2028-01-01");
    assert_eq!((in_2028.previous, in_2028.current), (50_000, 0));
}

/// ARCH27 K11-3 (D37): a tax-evidence write that failed was logged naming its checkout; a log
/// line with the checkout beside the payment's time ties the payer to the drive. The failure is
/// still logged, without the checkout.
#[test]
fn k11_3_a_failed_tax_evidence_write_is_logged_without_its_checkout() {
    let logs = crate::tests::captured_logs();
    let db = Client::new(
        crate::tests::Scripted::new(vec![]).fail_at("insert or ignore into tax_evidence", 1),
        "http://127.0.0.1:1",
        None,
    );
    let checkout = "ck_k11x3neverinalogline";
    ready(on_webhook(
        &db,
        checkout,
        &json!({"instrument_country": "DE"}),
        1_790_000_000,
    ));
    let lines = logs.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert!(
        lines.iter().any(|l| l.contains("tax evidence")),
        "the failure is logged: {lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains(checkout)),
        "a log line names the checkout: {lines:?}"
    );
}

/// REVIEW28 T2-3: a checkout row with free text in `business_vat_id` (written before the checkout
/// checked it) is journaled as the consumer it is: the OSS sale its evidence says, with no ID.
#[test]
fn t2_3_a_checkout_row_with_junk_in_business_vat_id_is_journaled_as_the_consumer_it_is() {
    let j = Journal::new();
    j.checkout("ck_fr", 12, "FR", "FR");
    j.setting(OSS_SINCE, "2021-07-01");
    j.db.exec(
        "update checkouts set business_vat_id = 'Deutsche Bank, Hauptstr. 1' where id = 'ck_fr'",
    );
    j.record(paid(1, "2026-10-20", "paid", "ck_fr", 4_990));
    assert_eq!(j.post_on("2026-10-21"), 1);
    let e = &j.entries()[0];
    assert_eq!((e.country, e.scheme.as_str()), (c("FR"), "oss"));
    assert_eq!(e.vat_id, None, "free text is not kept in the journal");
}

/// The state a failed run leaves: a refund recorded before its sale, the sale booked and the
/// refund's booking failed (a trigger refuses reversals), the failure over. The journal holds
/// event 2 only; the cursor (`max(event_id)`) is past the refund, event 1.
fn refund_stranded_below_the_cursor() -> Journal {
    let j = Journal::new();
    j.checkout("ck_de", 12, "DE", "DE");
    j.record_all(vec![
        Paid {
            provider_ref: Some("re_1"),
            ..paid(1, "2026-10-20", "refund", "ck_de", 4_990)
        },
        paid(2, "2026-10-20", "paid", "ck_de", 4_990),
    ]);
    j.db.exec("create trigger boom before insert on tax_journal when new.kind = 'reversal' begin select raise(abort, 'boom'); end");
    let now = Day::parse("2026-10-21").expect("a day").unix();
    assert!(
        ready(post(&j.svc.db, &Trust::Anything, now)).is_err(),
        "the refund's booking failed"
    );
    assert_eq!(j.booked_events(), vec![2], "the sale went in");
    j.db.exec("drop trigger boom");
    j
}

/// REVIEW28 T2-4: a reversal recorded before its sale is booked right after it - unless that
/// booking fails. Then the sale is in the journal, the cursor is past the reversal, and nothing
/// ever looked below it again: the books kept a sale whose money went back, silently. The next run
/// goes back to a reversal whose checkout has a sale in the journal's last entries.
#[test]
fn t2_4_a_refund_recorded_before_its_sale_is_booked_by_the_next_run_when_the_first_run_failed_after_the_sale(
) {
    let j = refund_stranded_below_the_cursor();
    assert_eq!(
        j.post_on("2026-10-22"),
        1,
        "the next run books the stranded refund"
    );
    assert_eq!(j.booked_events(), vec![2, 1], "the sale, then its refund");
    assert_eq!(j.sold(), 0, "the sale and its refund net to nothing");
    assert_eq!(j.post_on("2026-10-23"), 0, "nothing twice");
}

/// REVIEW28 T2-4: events the journal does not hold two days after they were recorded are counted
/// (the tick reports them to the watcher): a stranded reversal, whatever the reason. A sale
/// waiting for its euros is not counted, nor its reversals; neither is anything younger.
#[test]
fn t2_4_a_stranded_reversal_is_counted_as_unbooked_once_it_is_two_days_old() {
    let j = refund_stranded_below_the_cursor();
    let at = |day: &str| Day::parse(day).expect("a day").unix();
    let unbooked = |day: &str| ready(unbooked_old(&j.svc.db, at(day))).expect("counted");
    assert_eq!(unbooked("2026-10-21"), 0, "younger than two days");
    assert_eq!(unbooked("2026-10-23"), 1, "the refund is still not booked");
    j.post_on("2026-10-24");
    assert_eq!(unbooked("2026-10-25"), 0, "booked");
    // a zloty sale waits for its euros, and its refund with it: neither is counted
    let waiting = Journal::new();
    waiting.checkout("ck_pl", 12, "PL", "PL");
    waiting.record_all(vec![
        Paid {
            currency: Some("PLN"),
            ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
        },
        Paid {
            currency: Some("PLN"),
            ..paid(2, "2026-10-21", "refund", "ck_pl", 26_199)
        },
    ]);
    assert_eq!(waiting.post_on("2026-10-22"), 0);
    let n = ready(unbooked_old(&waiting.svc.db, at("2026-11-30"))).expect("counted");
    assert_eq!(n, 0, "waiting for the euros is not behind");
}

/// REVIEW28 T2-16: a run takes at most `EVENTS_PER_TICK` events, so the booking never grows with
/// the backlog in the invocation it shares with the upkeep; the query and the constant agree.
/// Before, the query took 500.
#[test]
fn t2_16_one_run_takes_the_number_of_events_the_constant_says() {
    assert!(
        crate::tax::EVENTS_SQL.ends_with(&format!("limit {}", crate::tax::EVENTS_PER_TICK)),
        "{}",
        crate::tax::EVENTS_SQL
    );
    assert_eq!(crate::tax::EVENTS_PER_TICK, 100);
}
