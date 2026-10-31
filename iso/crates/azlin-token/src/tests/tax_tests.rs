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

#[test]
fn the_tax_schema_splits_into_whole_statements_with_its_triggers_intact() {
    let stmts = azlin_proto::hrana::split_sql(TAX_SQL);
    let created = |what: &str| stmts.iter().filter(|s| s.starts_with(what)).count();
    // the sales' tables and the books' journal
    assert_eq!(created("create table if not exists"), 5);
    assert_eq!(created("create trigger if not exists"), 5);
    assert_eq!(stmts.len(), 5 + 5 + 4, "and four indexes");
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

// ---- payments in other currencies into the journal ----

use crate::tests::{ready, scripted_sent, Row};

/// A payment event as the journal's query reads it, with its currency and euros where it has
/// them (`payment_fx`).
fn event(
    id: i64,
    kind: &str,
    checkout: &str,
    currency: Option<&str>,
    charged: i64,
    eur: Option<i64>,
) -> Row {
    let day = Day::parse("2026-10-20").expect("a day").unix();
    vec![
        ("id", json!(id)),
        ("at", json!(day)),
        ("checkout_id", json!(checkout)),
        ("kind", json!(kind)),
        ("amount_cents", json!(charged)),
        ("provider_ref", serde_json::Value::Null),
        ("tier", json!("1TB")),
        ("method", json!("card")),
        ("months", json!(12)),
        ("business_vat_id", serde_json::Value::Null),
        ("checkout_ref", serde_json::Value::Null),
        (
            "fx_currency",
            currency.map_or(serde_json::Value::Null, |c| json!(c)),
        ),
        (
            "fx_eur_cents",
            eur.map_or(serde_json::Value::Null, |e| json!(e)),
        ),
    ]
}

/// The arguments of every journal insert, as JSON values in [`JOURNAL_COLUMNS`] order.
fn journal_inserts(
    sent: &std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) -> Vec<Vec<serde_json::Value>> {
    sent.lock()
        .unwrap()
        .iter()
        .filter(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into tax_journal")
        })
        .map(|s| s["args"].as_array().cloned().unwrap_or_default())
        .collect()
}

fn column(args: &[serde_json::Value], name: &str) -> String {
    let at = JOURNAL_COLUMNS
        .iter()
        .position(|c| *c == name)
        .expect("a column");
    args.get(at)
        .map(|a| a["value"].as_str().unwrap_or("").to_string())
        .unwrap_or_default()
}

#[test]
fn a_payment_in_another_currency_is_booked_at_its_settled_euros_and_waits_until_they_are_known() {
    let events = vec![
        event(1, "paid", "ck_pl", Some("PLN"), 26_199, None),
        event(2, "paid", "ck_ch", Some("CHF"), 5_590, Some(5_994)),
        event(3, "paid", "ck_de", None, 4_990, None),
    ];
    let (svc, _, sent) = scripted_sent(vec![("from payment_events pe", events)]);
    let booked = ready(post(
        &svc.db,
        Day::parse("2026-10-21").expect("a day").unix(),
    ))
    .expect("posted");
    assert_eq!(booked, 2, "the zloty payment waits for its euros");
    let rows = journal_inserts(&sent);
    assert_eq!(rows.len(), 2);
    assert_eq!(column(&rows[0], "checkout_id"), "ck_ch");
    assert_eq!(
        column(&rows[0], "gross_cents"),
        "5994",
        "the euros the provider settled"
    );
    assert_eq!(column(&rows[0], "currency"), "CHF");
    assert_eq!(column(&rows[0], "charged_cents"), "5590");
    assert_eq!(column(&rows[1], "checkout_id"), "ck_de");
    assert_eq!(column(&rows[1], "gross_cents"), "4990");
    assert_eq!(
        column(&rows[1], "currency"),
        "",
        "a euro sale has no other currency"
    );
}

#[test]
fn a_refund_in_francs_without_its_euros_mirrors_its_sale_in_proportion() {
    let mut sale = book_sale(
        &SaleInput {
            gross: 5_994,
            checkout_id: "ck_ch".into(),
            evidence: Evidence::decode("CH,CH,CH").expect("evidence"),
            charged: Some(azlin_tax::journal::Charged {
                currency: "CHF".into(),
                gross: 5_590,
            }),
            ..sale_input_fr()
        },
        &Context::default(),
    );
    sale = seal(sale, 1, GENESIS);
    let (svc, _, sent) = scripted_sent(vec![
        (
            "from payment_events pe",
            vec![event(5, "refund", "ck_ch", Some("CHF"), 2_000, None)],
        ),
        (
            "from tax_journal where checkout_id = ? and kind != 'reversal'",
            vec![journal_row(&sale)],
        ),
        (
            "select seq, hash from tax_journal",
            vec![vec![("seq", json!(1)), ("hash", json!(sale.hash))]],
        ),
    ]);
    let booked = ready(post(
        &svc.db,
        Day::parse("2026-10-21").expect("a day").unix(),
    ))
    .expect("posted");
    assert_eq!(booked, 1);
    let rows = journal_inserts(&sent);
    // 5994 x 2000 / 5590 = 2144.54 euros of the sale's own
    assert_eq!(column(&rows[0], "gross_cents"), "-2145");
    assert_eq!(column(&rows[0], "charged_cents"), "-2000");
    assert_eq!(column(&rows[0], "currency"), "CHF");
}

fn sale_input_fr() -> SaleInput {
    SaleInput {
        day: Day::parse("2026-10-10").expect("a day"),
        kind: Kind::Sale,
        checkout_id: "ck_x".into(),
        event_id: Some(7),
        provider: None,
        method: Some("card".into()),
        provider_ref: Some("pi_1".into()),
        gross: 4990,
        tier: "1TB".into(),
        months: 12,
        evidence: Evidence::decode("FR,FR,FR").expect("evidence"),
        business_vat_id: None,
        charged: None,
    }
}

/// A journal row as the database lists it.
fn journal_row(e: &Entry) -> Row {
    let opt = |o: &Option<String>| o.as_ref().map_or(serde_json::Value::Null, |s| json!(s));
    vec![
        ("seq", json!(e.seq)),
        ("day", json!(e.day.0)),
        ("kind", json!(e.kind.as_str())),
        ("checkout_id", json!(e.checkout_id)),
        (
            "event_id",
            e.event_id.map_or(serde_json::Value::Null, |i| json!(i)),
        ),
        ("provider", opt(&e.provider)),
        ("method", opt(&e.method)),
        ("provider_ref", opt(&e.provider_ref)),
        ("country", json!(e.country.as_str())),
        ("scheme", json!(e.scheme.as_str())),
        ("rate_permille", json!(e.rate_permille)),
        ("gross_cents", json!(e.gross)),
        ("net_cents", json!(e.net)),
        ("vat_cents", json!(e.vat)),
        ("month", json!(e.month.to_string())),
        ("quarter", json!(e.quarter.to_string())),
        ("corrects_period", serde_json::Value::Null),
        ("evidence", json!(e.evidence.encode())),
        ("rule", json!(e.rule.as_str())),
        ("conflict", json!(if e.conflict { 1 } else { 0 })),
        ("service", json!(e.service)),
        ("vat_id", opt(&e.vat_id)),
        (
            "currency",
            e.charged
                .as_ref()
                .map_or(serde_json::Value::Null, |c| json!(c.currency)),
        ),
        (
            "charged_cents",
            e.charged
                .as_ref()
                .map_or(serde_json::Value::Null, |c| json!(c.gross)),
        ),
        ("prev_hash", json!(e.prev_hash)),
        ("hash", json!(e.hash)),
    ]
}

// ---- a journal database that keeps its tables between runs ----

use azlin_proto::hrana::{Client, HttpPost, Row as DbRow};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// One payment event of [`Books`]: its `payment_events` row and its `payment_fx` row.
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

/// What [`Books`] holds.
#[derive(Default)]
struct Tables {
    events: Vec<Paid>,
    /// Every checkout's evidence: `(checkout, item, country)`.
    evidence: Vec<(&'static str, &'static str, &'static str)>,
    settings: Vec<(&'static str, String)>,
    /// The journal, each row in [`JOURNAL_COLUMNS`] order.
    journal: Vec<Vec<Value>>,
    /// The cursor (`pe.id > ?`) of every events query, in order.
    cursors: Vec<i64>,
}

impl Tables {
    fn cell<'a>(row: &'a [Value], column: &str) -> &'a Value {
        let at = JOURNAL_COLUMNS
            .iter()
            .position(|c| *c == column)
            .expect("a journal column");
        &row[at]
    }

    fn booked(&self, id: i64) -> bool {
        self.journal
            .iter()
            .any(|r| Self::cell(r, "event_id").as_i64() == Some(id))
    }

    /// A sale in another currency whose euros are not known yet.
    fn waits(p: &Paid) -> bool {
        p.kind == "paid" && p.currency.is_some() && p.eur.is_none()
    }

    /// The journal as entries, in order.
    fn entries(&self) -> Vec<Entry> {
        let cols: Vec<String> = JOURNAL_COLUMNS.iter().map(|c| c.to_string()).collect();
        self.journal
            .iter()
            .map(|r| {
                entry_of(DbRow {
                    cols: &cols,
                    values: r,
                })
                .expect("a journal row parses")
            })
            .collect()
    }

    /// A journal row with its column names, as `select *` gives it.
    fn journal_row(row: &[Value]) -> Answer {
        (JOURNAL_COLUMNS.to_vec(), vec![row.to_vec()])
    }
}

/// A statement's answer: its columns and rows.
type Answer = (Vec<&'static str>, Vec<Vec<Value>>);

/// A database holding the journal's tables that answers the statements [`post`] sends as SQLite
/// does, where [`Scripted`](crate::tests::Scripted) gives the same rows whatever the arguments:
/// the events query gives only the events after its cursor (`pe.id > ?`), of the four kinds, not
/// in the journal and not a sale still waiting for its euros; the waiting query names the oldest
/// sale in another currency the journal has not booked (only one without its euros when its SQL
/// asks `fx.eur_cents is null`); a journal insert is kept for the next run. A statement it does
/// not know fails the test.
#[derive(Clone, Default)]
struct Books(Arc<Mutex<Tables>>);

impl Books {
    /// The event each journal entry books, in the journal's order.
    fn booked_events(&self) -> Vec<i64> {
        let t = self.0.lock().unwrap();
        t.journal
            .iter()
            .filter_map(|r| Tables::cell(r, "event_id").as_i64())
            .collect()
    }

    fn entries(&self) -> Vec<Entry> {
        self.0.lock().unwrap().entries()
    }

    fn answer(&self, sql: &str, args: &[Value]) -> Answer {
        let mut t = self.0.lock().unwrap();
        let int = |i: usize| args.get(i).and_then(Value::as_i64).unwrap_or(0);
        let text = |i: usize| {
            args.get(i)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let one = |col: &'static str, v: Value| (vec![col], vec![vec![v]]);
        if sql.starts_with("create table") {
            return (vec![], vec![]);
        }
        if sql.starts_with("insert into tax_journal") {
            t.journal.push(args.to_vec());
            return (vec![], vec![]);
        }
        if sql.contains("coalesce(max(event_id), 0) as n from tax_journal") {
            let max = t
                .journal
                .iter()
                .filter_map(|r| Tables::cell(r, "event_id").as_i64())
                .max()
                .unwrap_or(0);
            return one("n", Value::Integer(max));
        }
        if sql.contains("select settled_day from payment_fx where event_id") {
            let id = int(0);
            let day = t
                .events
                .iter()
                .find(|p| p.id == id && p.eur.is_some())
                .map(day_of);
            return one("settled_day", day.map_or(Value::Null, Value::Integer));
        }
        if sql.contains("select min(fx.event_id) as n from payment_fx") {
            let only_without_euros = sql.contains("fx.eur_cents is null");
            let first = t
                .events
                .iter()
                .filter(|p| p.kind == "paid" && p.currency.is_some() && !t.booked(p.id))
                .filter(|p| !only_without_euros || p.eur.is_none())
                .map(|p| p.id)
                .min();
            return one("n", first.map_or(Value::Null, Value::Integer));
        }
        if sql.contains("select count(*) as n from payment_fx") {
            let before = int(0);
            let n = t
                .events
                .iter()
                .filter(|p| Tables::waits(p) && day_of(p) < before && !t.booked(p.id))
                .count();
            return one("n", Value::Integer(n as i64));
        }
        if sql.contains("from payment_events pe left join checkouts") {
            let kinds = ["paid", "sepa_return", "chargeback", "refund"];
            let mut due: Vec<&Paid> = if sql.contains("pe.checkout_id = ? and pe.id < ?") {
                // the reversals of checkout `?` recorded before its sale, event `?`
                let (checkout, before) = (text(0), int(1));
                t.events
                    .iter()
                    .filter(|p| p.checkout == checkout && p.id < before)
                    .filter(|p| p.kind != "paid" && kinds.contains(&p.kind))
                    .filter(|p| !t.booked(p.id))
                    .collect()
            } else {
                let after = int(0);
                t.cursors.push(after);
                t.events
                    .iter()
                    .filter(|p| p.id > after && kinds.contains(&p.kind))
                    .filter(|p| !Tables::waits(p) && !t.booked(p.id))
                    .collect()
            };
            due.sort_by_key(|p| p.id);
            let rows = due
                .iter()
                .take(500)
                .map(|p| {
                    vec![
                        Value::Integer(p.id),
                        Value::Integer(day_of(p)),
                        Value::from(p.checkout),
                        Value::from(p.kind),
                        Value::Integer(p.charged),
                        Value::from(p.provider_ref),
                        Value::from("1TB"),
                        Value::from("card"),
                        Value::Integer(12),
                        Value::Null,
                        Value::Null,
                        Value::from(p.currency),
                        Value::from(p.eur),
                    ]
                })
                .collect();
            let cols = vec![
                "id",
                "at",
                "checkout_id",
                "kind",
                "amount_cents",
                "provider_ref",
                "tier",
                "method",
                "months",
                "business_vat_id",
                "checkout_ref",
                "fx_currency",
                "fx_eur_cents",
            ];
            return (cols, rows);
        }
        if sql.contains("select seq, hash from tax_journal order by seq desc limit 1") {
            let rows = t
                .journal
                .last()
                .map(|r| {
                    vec![
                        Tables::cell(r, "seq").clone(),
                        Tables::cell(r, "hash").clone(),
                    ]
                })
                .into_iter()
                .collect();
            return (vec!["seq", "hash"], rows);
        }
        if sql.contains("from tax_settings where key like 'registered:%'") {
            let rows = t
                .settings
                .iter()
                .filter(|(k, _)| k.starts_with(REGISTERED_PREFIX))
                .map(|(k, v)| vec![Value::from(*k), Value::from(v.as_str())])
                .collect();
            return (vec!["key", "value"], rows);
        }
        if sql.contains("select value from tax_settings where key = ?") {
            let key = text(0);
            let rows = t
                .settings
                .iter()
                .filter(|(k, _)| *k == key)
                .map(|(_, v)| vec![Value::from(v.as_str())])
                .collect();
            return (vec!["value"], rows);
        }
        if sql.contains("as previous") && sql.contains("from tax_journal") {
            let (previous_from, from, to) = (int(0), int(1), int(3));
            let mut sums = (0, 0);
            for r in &t.journal {
                let scheme = Tables::cell(r, "scheme").as_str().unwrap_or("");
                let country = Tables::cell(r, "country").as_str().unwrap_or("");
                if !matches!(scheme, "domestic" | "oss") || country == "DE" {
                    continue;
                }
                let day = Tables::cell(r, "day").as_i64().unwrap_or(0);
                let net = Tables::cell(r, "net_cents").as_i64().unwrap_or(0);
                if (previous_from..from).contains(&day) {
                    sums.0 += net;
                }
                if (from..to).contains(&day) {
                    sums.1 += net;
                }
            }
            let row = vec![Value::Integer(sums.0), Value::Integer(sums.1)];
            return (vec!["previous", "current"], vec![row]);
        }
        if sql.contains("select item, country from tax_evidence where checkout_id = ?") {
            let checkout = text(0);
            let rows = t
                .evidence
                .iter()
                .filter(|(c, _, _)| *c == checkout)
                .map(|(_, item, country)| vec![Value::from(*item), Value::from(*country)])
                .collect();
            return (vec!["item", "country"], rows);
        }
        if sql.contains("select * from tax_journal where checkout_id = ? and kind != 'reversal'") {
            // the newest sale of the checkout; the one naming `provider_ref = ?`; the newest
            // booked from an event before `event_id < ?`
            let checkout = text(0);
            let named = sql.contains("provider_ref = ?").then(|| text(1));
            let before = sql.contains("event_id < ?").then(|| int(1));
            let by_event = sql.contains("order by event_id desc");
            let newest = t
                .journal
                .iter()
                .filter(|r| Tables::cell(r, "checkout_id").as_str() == Some(checkout.as_str()))
                .filter(|r| Tables::cell(r, "kind").as_str() != Some("reversal"))
                .filter(|r| {
                    named
                        .as_deref()
                        .is_none_or(|n| Tables::cell(r, "provider_ref").as_str() == Some(n))
                })
                .filter(|r| {
                    let event = Tables::cell(r, "event_id").as_i64();
                    before.is_none_or(|b| event.is_none_or(|e| e < b))
                })
                .max_by_key(|r| {
                    let event = Tables::cell(r, "event_id").as_i64().unwrap_or(-1);
                    let seq = Tables::cell(r, "seq").as_i64().unwrap_or(0);
                    (if by_event { event } else { 0 }, seq)
                });
            return match newest {
                Some(r) => Tables::journal_row(r),
                None => (JOURNAL_COLUMNS.to_vec(), vec![]),
            };
        }
        if sql.contains("as reversed_charged")
            && sql.contains("from tax_journal where checkout_id = ?")
        {
            // a checkout's sales and reversals
            let checkout = text(0);
            let mut sums = [0i64; 4];
            for r in &t.journal {
                if Tables::cell(r, "checkout_id").as_str() != Some(checkout.as_str()) {
                    continue;
                }
                let gross = Tables::cell(r, "gross_cents").as_i64().unwrap_or(0);
                let charged = Tables::cell(r, "charged_cents").as_i64().unwrap_or(0);
                if Tables::cell(r, "kind").as_str() == Some("reversal") {
                    sums[1] -= gross;
                    sums[3] -= charged;
                } else {
                    sums[0] += gross;
                    sums[2] += charged;
                }
            }
            let cols = vec!["sold", "reversed", "sold_charged", "reversed_charged"];
            return (
                cols,
                vec![sums.iter().map(|n| Value::Integer(*n)).collect()],
            );
        }
        if sql.contains("select 1 as w from payment_events p where p.checkout_id = ?") {
            let checkout = text(0);
            let waits = t
                .events
                .iter()
                .any(|p| p.checkout == checkout && p.kind == "paid" && !t.booked(p.id));
            let rows = if waits {
                vec![vec![Value::Integer(1)]]
            } else {
                vec![]
            };
            return (vec!["w"], rows);
        }
        panic!("the journal's fake does not know this statement: {sql}");
    }
}

/// An event's day, as `payment_events.at` holds it.
fn day_of(p: &Paid) -> i64 {
    Day::parse(p.day).expect("a day").unix()
}

impl HttpPost for Books {
    fn post_json<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let v: Json = serde_json::from_slice(&body).unwrap_or_default();
        let mut results = Vec::new();
        for r in v["requests"].as_array().cloned().unwrap_or_default() {
            if r["type"].as_str() != Some("execute") {
                results.push(json!({"type": "ok", "response": {"type": "close"}}));
                continue;
            }
            let sql = r["stmt"]["sql"].as_str().unwrap_or("");
            let args: Vec<Value> = r["stmt"]["args"]
                .as_array()
                .map(|a| a.iter().map(Value::from_json).collect())
                .unwrap_or_default();
            let (cols, rows) = self.answer(sql, &args);
            let result = json!({
                "cols": cols.iter().map(|c| json!({ "name": c })).collect::<Vec<_>>(),
                "rows": rows
                    .iter()
                    .map(|r| r.iter().map(Value::to_json).collect::<Vec<_>>())
                    .collect::<Vec<_>>(),
                "affected_row_count": 1,
            });
            results.push(json!({"type": "ok", "response": {"type": "execute", "result": result}}));
        }
        let body = serde_json::to_vec(&json!({ "results": results })).unwrap_or_default();
        Box::pin(async move { Ok((200, body)) })
    }
}

/// [`post`] on `books` on `day`: the number of entries it booked.
fn post_on(books: &Books, day: &str) -> usize {
    let db = Client::new(books.clone(), "http://127.0.0.1:1", None);
    ready(post(&db, Day::parse(day).expect("a day").unix())).expect("posted")
}

#[test]
fn a_sale_whose_euros_arrive_after_a_later_event_was_booked_is_booked() {
    let books = Books::default();
    {
        let mut t = books.0.lock().unwrap();
        t.events = vec![
            Paid {
                currency: Some("PLN"),
                ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
            },
            paid(2, "2026-10-20", "paid", "ck_de", 4_990),
            Paid {
                currency: Some("PLN"),
                ..paid(3, "2026-10-21", "refund", "ck_pl", 26_199)
            },
        ];
        t.evidence = vec![
            ("ck_pl", "declared", "PL"),
            ("ck_pl", "ip", "PL"),
            ("ck_de", "declared", "DE"),
            ("ck_de", "ip", "DE"),
        ];
    }
    // the zloty sale waits for its euros, its refund with it; the euro sale after it is booked
    assert_eq!(post_on(&books, "2026-10-22"), 1);
    assert_eq!(books.booked_events(), vec![2]);
    // its euros arrive after the euro sale was booked (providers::routes record_settlement)
    books.0.lock().unwrap().events[0].eur = Some(6_150);
    assert_eq!(
        post_on(&books, "2026-10-23"),
        2,
        "the sale and the refund that waited for it are booked"
    );
    assert_eq!(books.booked_events(), vec![2, 1, 3]);
    let entries = books.entries();
    assert_eq!(entries[1].kind, Kind::Sale);
    assert_eq!(entries[1].gross, 6_150, "at the euros the provider settled");
    assert_eq!(
        entries[1]
            .charged
            .as_ref()
            .map(|c| (c.currency.as_str(), c.gross)),
        Some(("PLN", 26_199))
    );
    assert_eq!(entries[2].kind, Kind::Reversal);
    assert_eq!(entries[2].gross, -6_150, "the whole sale back");
    // while the sale was not booked, every run's cursor stayed before it
    let cursors = books.0.lock().unwrap().cursors.clone();
    assert_eq!(cursors.len(), 2, "{cursors:?}");
    assert!(cursors.iter().all(|c| *c < 1), "{cursors:?}");
    // and nothing is booked twice
    assert_eq!(post_on(&books, "2026-10-24"), 0);
    assert_eq!(books.booked_events(), vec![2, 1, 3]);
}

/// TESTREVIEW27 (purchase.rs:153, out of order): a refund recorded before its sale (its webhook
/// ahead of the payment's, `payments::late_sale`) waits for the sale and is booked right after
/// it, taking all of it back. Before, the run skipped the refund for its unbooked sale, booked the
/// sale, and its cursor passed the refund for good: the books kept a sale whose money went back.
#[test]
fn a_refund_recorded_before_its_sale_is_booked_right_after_it() {
    let books = Books::default();
    {
        let mut t = books.0.lock().unwrap();
        t.events = vec![
            Paid {
                provider_ref: Some("re_1"),
                ..paid(1, "2026-10-20", "refund", "ck_de", 4_990)
            },
            paid(2, "2026-10-20", "paid", "ck_de", 4_990),
        ];
        t.evidence = vec![("ck_de", "declared", "DE"), ("ck_de", "ip", "DE")];
    }
    assert_eq!(post_on(&books, "2026-10-21"), 2);
    assert_eq!(
        books.booked_events(),
        vec![2, 1],
        "the sale, then its refund"
    );
    let e = books.entries();
    assert_eq!((e[0].kind, e[1].kind), (Kind::Sale, Kind::Reversal));
    assert_eq!(e[0].gross, 4_990);
    assert_eq!(e[1].gross, -4_990, "the whole sale back");
    assert_eq!(e[1].vat, -e[0].vat);
    assert_eq!(e[1].seq, e[0].seq + 1, "chained after it");
    assert_eq!(post_on(&books, "2026-10-22"), 0, "nothing twice");
}

/// A monthly plan in France under the OSS: one checkout, a sale every month.
fn french_plan(events: Vec<Paid>) -> Books {
    let books = Books::default();
    {
        let mut t = books.0.lock().unwrap();
        t.events = events;
        t.evidence = vec![("ck_m", "declared", "FR"), ("ck_m", "ip", "FR")];
        t.settings = vec![(OSS_SINCE, "2021-07-01".to_string())];
    }
    books
}

#[test]
fn a_reversal_mirrors_the_payment_it_reverses_not_the_newest() {
    let books = french_plan(vec![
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
    assert_eq!(post_on(&books, "2026-10-13"), 3);
    let e = books.entries();
    assert_eq!(
        (e[0].quarter, e[1].quarter),
        (Quarter::new(2026, 3), Quarter::new(2026, 4))
    );
    assert_eq!(e[0].scheme, azlin_tax::journal::Scheme::Oss);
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

#[test]
fn a_reversal_naming_no_payment_mirrors_the_newest_sale_before_it() {
    let books = french_plan(vec![
        Paid {
            provider_ref: Some("PM_SEP"),
            ..paid(1, "2026-09-05", "paid", "ck_m", 599)
        },
        paid(2, "2026-09-20", "refund", "ck_m", 599),
        Paid {
            provider_ref: Some("PM_OCT"),
            ..paid(3, "2026-10-05", "paid", "ck_m", 599)
        },
    ]);
    assert_eq!(post_on(&books, "2026-10-06"), 3);
    let e = books.entries();
    assert_eq!(e[1].kind, Kind::Reversal);
    assert_eq!(e[1].quarter, Quarter::new(2026, 3));
    assert_eq!(
        e[1].corrects_period, None,
        "the September sale it reverses is of its own quarter"
    );
    assert_eq!(e[1].provider_ref.as_deref(), Some("PM_SEP"), "the sale's");
}

#[test]
fn a_refund_then_a_chargeback_reverse_at_most_the_sale_in_total() {
    let books = french_plan(vec![
        paid(1, "2026-10-05", "paid", "ck_m", 4_990),
        paid(2, "2026-10-08", "refund", "ck_m", 3_000),
        // the payer's bank takes the whole payment back after the refund
        paid(3, "2026-10-20", "chargeback", "ck_m", 4_990),
        // and the same chargeback recorded twice (payment_events has no unique index)
        paid(4, "2026-10-20", "chargeback", "ck_m", 4_990),
    ]);
    assert_eq!(post_on(&books, "2026-10-21"), 4);
    let e = books.entries();
    let back: Vec<i64> = e.iter().skip(1).map(|e| e.gross).collect();
    assert_eq!(
        back,
        vec![-3_000, -1_990, 0],
        "the books never take back more than was sold"
    );
    assert_eq!(e[0].gross + back.iter().sum::<i64>(), 0);
    assert_eq!(
        books.booked_events(),
        vec![1, 2, 3, 4],
        "each event booked once"
    );
}

#[test]
fn a_reversal_in_another_currency_takes_back_at_most_what_is_left_in_both() {
    let books = french_plan(vec![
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
    assert_eq!(post_on(&books, "2026-10-21"), 3);
    let e = books.entries();
    let charged = |e: &Entry| e.charged.as_ref().map_or(0, |c| c.gross);
    assert_eq!((e[1].gross, charged(&e[1])), (-2_145, -2_000));
    assert_eq!(
        (e[2].gross, charged(&e[2])),
        (-3_849, -3_590),
        "what is left of the sale, in euros and in francs"
    );
}

#[test]
fn a_receipt_names_what_was_charged() {
    let books = Books::default();
    {
        let mut t = books.0.lock().unwrap();
        t.events = vec![
            Paid {
                currency: Some("PLN"),
                eur: Some(6_150),
                ..paid(1, "2026-10-20", "paid", "ck_pl", 26_199)
            },
            paid(2, "2026-10-20", "paid", "ck_de", 4_990),
        ];
        t.evidence = vec![
            ("ck_pl", "declared", "PL"),
            ("ck_pl", "ip", "PL"),
            ("ck_de", "declared", "DE"),
            ("ck_de", "ip", "DE"),
        ];
    }
    assert_eq!(post_on(&books, "2026-10-21"), 2);
    let db = Client::new(books.clone(), "http://127.0.0.1:1", None);
    let pl = ready(receipt(&db, "ck_pl"))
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
    let booked = books
        .entries()
        .iter()
        .find(|e| e.checkout_id == "ck_pl")
        .map(|e| e.gross)
        .expect("the booking");
    assert_eq!((eur.cents, booked), (6_150, 6_150), "the booked euros");
    assert_eq!(eur.rate_day, "2026-10-20");
    assert!(!eur.rate_source.is_empty(), "{eur:?}");
    let de = ready(receipt(&db, "ck_de")).unwrap().expect("booked");
    assert_eq!(
        (de["currency"].as_str(), de["gross_cents"].as_i64()),
        (Some("EUR"), Some(4_990))
    );
    let de_wire: azlin_contract::ReceiptWire = serde_json::from_value(de).expect("a receipt");
    assert_eq!(de_wire.eur, None, "a euro sale names no other euros");
    assert_eq!(
        ready(receipt(&db, "ck_none")).unwrap(),
        None,
        "no sale, no receipt"
    );
    // a database that fails is an error, never "no receipt"
    let (svc, _, _, _) = crate::tests::scripted_failing(vec![], vec!["from tax_journal"]);
    assert!(ready(receipt(&svc.db, "ck_pl")).is_err());
}

/// A French consumer's card payments under one checkout, before any OSS registration: what the
/// EUR 10,000 threshold decides (TAX-PLAN.md §2).
fn french_consumer(events: Vec<Paid>) -> Books {
    let books = Books::default();
    {
        let mut t = books.0.lock().unwrap();
        t.events = events;
        t.evidence = vec![("ck_fr", "declared", "FR"), ("ck_fr", "ip", "FR")];
    }
    books
}

/// Each entry's scheme and rate, in the journal's order.
fn schemes(books: &Books) -> Vec<(Scheme, u32)> {
    books
        .entries()
        .iter()
        .map(|e| (e.scheme, e.rate_permille))
        .collect()
}

#[test]
fn a_run_whose_sales_cross_eur_10000_books_the_crossing_sale_through_the_oss() {
    // nets at German VAT: 5,000 + 4,000 = 9,000 under the line; the third sale's 2,000 crosses
    // it; the fourth is in a new year whose previous year is over it. All in one run.
    let books = french_consumer(vec![
        paid(1, "2026-12-01", "paid", "ck_fr", 595_000),
        paid(2, "2026-12-02", "paid", "ck_fr", 476_000),
        paid(3, "2026-12-03", "paid", "ck_fr", 238_000),
        paid(4, "2027-01-02", "paid", "ck_fr", 11_900),
    ]);
    assert_eq!(post_on(&books, "2027-01-03"), 4);
    assert_eq!(
        schemes(&books),
        vec![
            (Scheme::Domestic, 190),
            (Scheme::Domestic, 190),
            (Scheme::Oss, 200),
            (Scheme::Oss, 200),
        ],
        "the crossing sale and every one after it through the OSS at the French rate"
    );
    let e = books.entries();
    assert_eq!(e[0].net + e[1].net, 900_000);
    assert!(e.iter().all(|e| e.country == c("FR")));
}

#[test]
fn a_new_years_sales_count_last_years_total_as_last_years() {
    // last year 9,000 net: under the line. This year's first 2,000 is home-taxed: the year
    // before counts against "previous", never as this year's (which would cross 10,000). Once
    // with both sales in one run, once with last year's booked by an earlier run.
    for earlier_run in [false, true] {
        let books = french_consumer(vec![paid(1, "2026-12-30", "paid", "ck_fr", 1_071_000)]);
        let mut booked = 0;
        if earlier_run {
            booked += post_on(&books, "2026-12-31");
        }
        let next = paid(2, "2027-01-02", "paid", "ck_fr", 238_000);
        books.0.lock().unwrap().events.push(next);
        booked += post_on(&books, "2027-01-03");
        assert_eq!(booked, 2, "earlier run: {earlier_run}");
        assert_eq!(
            schemes(&books),
            vec![(Scheme::Domestic, 190), (Scheme::Domestic, 190)],
            "earlier run: {earlier_run}"
        );
    }
    // a sale of 11,000 net crosses the line itself; the next year sees it as previous and
    // its first sale goes through the OSS at once
    let books = french_consumer(vec![paid(1, "2026-11-30", "paid", "ck_fr", 1_309_000)]);
    assert_eq!(post_on(&books, "2026-12-01"), 1);
    let next = paid(2, "2027-01-02", "paid", "ck_fr", 11_900);
    books.0.lock().unwrap().events.push(next);
    assert_eq!(post_on(&books, "2027-01-03"), 1);
    assert_eq!(
        schemes(&books),
        vec![(Scheme::Oss, 200), (Scheme::Oss, 200)]
    );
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
