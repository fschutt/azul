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
